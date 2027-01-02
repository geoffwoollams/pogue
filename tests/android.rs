//! Android games through Pogue's own commands (`--test-android-…`, `--run`, `--stop`, `--list-games`), each test in a
//! home of its own, with a small script in place of waydroid-pogue and its downloads served from here.
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod common;
use common::ours;

const FAKE: &str = r#"#!/bin/bash
# what waydroid-pogue does, without Android: its games are lines in games/, `launch` runs until `stop`
H=$WAYDROID_POGUE_HOME; mkdir -p "$H/games"; echo "$*" >> "$H/calls"
[ "$WAYDROID_POGUE_BY" = pogue ] || echo "$*" >> "$H/by-others"
game() { printf '{"package":"%s","label":"%s","version":"1.0","icon":null,"updated":1}' "$1" "$(cat "$H/games/$1")"; }
case "$1" in
  check) i=false; [ -f "$H/images/system.img" ] && [ -f "$H/images/vendor.img" ] && i=true
         echo "{\"setup\":[$(cat "$H/setup" 2>/dev/null)],\"translator\":\"ndk\",\"images\":$i,\"wayland\":\"/run/x\",\"addons\":[]}" ;;
  addon) shift 2; for z in "${@:2}"; do [ -f "$z" ] || exit 1; done; rm -rf "$H/addons/$1" 2>/dev/null; mkdir -p "$H/addons" && mkdir "$H/addons/$1" || { echo "waydroid-pogue: Directory not empty (os error 39)" >&2; exit 1; } ;;
  install) f=$2; [ -f "$H/slow" ] && sleep 2; case "$f" in *bad*) echo "waydroid-pogue: installing $f: install failed: Failure [INSTALL_FAILED_NO_MATCHING_ABIS: x]" >&2; exit 1;; esac
           p=com.test.$(basename "${f%.*}"); basename "${f%.*}" > "$H/games/$p"; echo "[$(game "$p")]" ;;
  apps) [ "$2" = --refresh ] && touch "$H/apps.json"; s=; printf '['; for g in "$H"/games/*; do [ -f "$g" ] || continue; printf '%s' "$s"; game "$(basename "$g")"; s=,; done; echo ']' ;;
  uninstall) [ -f "$H/half-gone" ] && rm -rf "$H/saves/$2"; [ -f "$H/uninstall-fails" ] && { echo "waydroid-pogue: it stays" >&2; exit 1; }
             rm "$H/games/$2"; rm -rf "$H/saves/$2" ;;
  backup) [ -f "$H/backup-fails" ] && { echo "waydroid-pogue: no room" >&2; exit 1; }
          python3 -Ic 'import sys, os, zipfile
h, p, to = sys.argv[1:]; z = zipfile.ZipFile(to, "x"); z.writestr("backup.json", "{\"package\":\"%s\"}" % p)
z.writestr("apk/base.apk", open(h + "/games/" + p).read()); z.writestr("obb/main.obb", "large"); s = h + "/saves/" + p
if os.path.exists(s): z.write(s, "data/files/save")' "$H" "$2" "$3" || exit 1; echo "$3" ;;
  restore) [ -f "$H/slow-restore" ] && sleep 1; [ -f "$H/restore-fails" ] && { echo "waydroid-pogue: no way" >&2; exit 1; }
          python3 -Ic 'import sys, os, json, zipfile
h, f = sys.argv[1:]; z = zipfile.ZipFile(f); p = json.loads(z.read("backup.json"))["package"]; assert z.read("obb/main.obb") == b"large"
open(h + "/restored", "w").write(" ".join(sorted(z.namelist()))); assert z.read("apk/base.apk").decode() == open(h + "/games/" + p).read()
os.makedirs(h + "/saves", exist_ok=True); open(h + "/saves/" + p, "wb").write(z.read("data/files/save"))' "$H" "$2" || exit 1; echo '[]' ;;
  launch) env | grep '^POGUE_OVERLAY_' | sort > "$H/menu"
          case "$2" in *broken*) echo "waydroid-pogue: it went wrong" >&2; exit 1;; esac
          [ -f "$H/slow-start" ] && { trap 'echo asked to end >> "$H/calls"; exit 0' TERM; for i in {1..100}; do sleep 0.05; done; }
          touch "$H/running"; echo "waydroid-pogue: $2 launched 5 ms after the request" >&2; case "$2" in *crash*) sleep "$(cat "$H/crash-after" 2>/dev/null || echo 1)"
          echo "waydroid-pogue: the game crashed$(cat "$H/crash-why" 2>/dev/null)" >&2; rm -f "$H/running"; exit 1;; esac; while [ -f "$H/running" ]; do sleep 0.05; done ;;
  stop) [ "$2" = --unused ] && [ -f "$H/in-use" ] && exit 3; rm -f "$H/running" ;;
  setup) rm "$H/setup" ;;
  about) p=com.test.$(basename "${2%.*}"); plan=install; [ -f "$H/games/$p" ] && plan=$(cat "$H/plan" 2>/dev/null || echo play); echo "{\"package\":\"$p\",\"plan\":\"$plan\"}" ;;
  icons) case "$2" in --register) touch "$H/icons" ;; --unregister) rm "$H/icons" ;; *) s=false; [ -f "$H/icons" ] && s=true; echo "{\"shown\":$s,\"setup\":false}" ;; esac ;;
  window) echo '{"shown":true}'; while read -r l; do echo "$l" >> "$H/window"; if [ -f "$H/close-at" ] && [[ $l == *"$(cat "$H/close-at")"* ]]; then echo '{"closed":true}'; exit; fi
          [[ $l == *'"buttons":[]'* ]] && continue; while [ -f "$H/unread" ]; do sleep 0.05; done; echo "{\"pressed\":$(cat "$H/press" 2>/dev/null || echo 0)}"; done; echo over >> "$H/window" ;;
  packages) all=$(cat "$H/access-all" 2>/dev/null || echo enabled); s=; printf '['; for g in "$H"/games/*; do [ -f "$g" ] || continue; g=$(basename "$g"); is=$(cat "$H/access/$g" 2>/dev/null || echo default)
          may=true; [ "$is" = disabled ] || [ "$is $all" = "default disabled" ] && may=false
          printf '%s{"package":"%s","versionCode":"1","label":"x","internet":"%s","internetAllowed":%s,"size":1,"cache":0}' "$s" "$g" "$is" "$may"; s=,; done; echo ']' ;;
  disablenet|enablenet|defaultnet) [ -f "$H/names-fail" ] && { echo "waydroid-pogue: keeping games from the network: no" >&2; exit 1; }
          mkdir -p "$H/access"; case "$1" in defaultnet) rm -f "$H/access/$2" ;; *) echo "${1%net}d" > "$H/access/$2" ;; esac ;;
  version) [ -f "$H/older" ] || echo "{\"version\":\"9\",\"can\":[\"internet-only\"$(cat "$H/can" 2>/dev/null)]}" ;;
  --help) [ -f "$H/old" ] || echo "launch <package> [--no-network | --local-network]" >&2; [ -f "$H/old" ] || [ -f "$H/older" ] || echo "disablenet [package]" >&2 ;;
esac
"#;

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(cmd: &mut Command) -> Output {
    let o = cmd.output().unwrap();
    assert!(o.status.success(), "{cmd:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    o
}

fn sha256(p: &Path) -> String {
    let o = run(Command::new("sha256sum").arg(p));
    String::from_utf8_lossy(&o.stdout)[..64].to_string()
}

impl Home {
    /// A home with the runtime's downloads in `srv/`, and their list there, each at `base` + its file name.
    fn new(name: &str, base: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-android-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        for d in ["srv", "bin", "run"] {
            std::fs::create_dir_all(h.0.join(d)).unwrap();
        }
        // (a computer without newuidmap has the tests too)
        h.script(&h.0.join("bin/newuidmap"), "#!/bin/sh\n");
        h.publish("1", base);
        h
    }

    fn script(&self, p: &Path, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(p, text).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn srv(&self) -> PathBuf {
        self.0.join("srv")
    }

    /// The downloads of version `v`.
    fn publish(&self, v: &str, base: &str) {
        let s = self.srv();
        let base = if base.is_empty() { format!("{}/", s.display()) } else { base.to_string() };
        std::fs::create_dir_all(s.join("t")).unwrap();
        self.script(&s.join("t/waydroid-pogue"), &format!("{FAKE}# version {v}\n"));
        run(Command::new("tar").arg("-cJf").arg(s.join("runtime")).arg("-C").arg(s.join("t")).arg("."));
        let mut list = String::from("# a comment\n");
        for n in ["runtime", "system", "vendor", "ndk", "houdini"] {
            let f = s.join(n);
            if n == "system" || n == "vendor" {
                let raw = s.join(format!("{n}.raw"));
                std::fs::write(&raw, format!("{n} {v} ").repeat(200_000)).unwrap();
                run(Command::new("sh").arg("-c").arg("xz -0 --x86 --lzma2=dict=1MiB -c \"$1\" > \"$2\"").arg("sh").arg(&raw).arg(&f));
            } else if n != "runtime" {
                std::fs::write(&f, format!("{n} {v}").repeat(20_000)).unwrap();
            }
            let name = if ["runtime", "system", "vendor"].contains(&n) { n.to_string() } else { format!("addon/{n}") };
            list += &format!("{name} v{v} {} 0 {base}{n}\n", sha256(&f));
            // one for a Pogue that isn't out yet
            list += &format!("{name} v99 {} 999.0 {base}nothing\n", "0".repeat(64));
        }
        std::fs::write(s.join("list"), list).unwrap();
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        let path = format!("{}:{}", self.0.join("bin").display(), std::env::var("PATH").unwrap());
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", path).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("WAYLAND_DISPLAY", "none").env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_ANDROID_LIST", self.srv().join("list")).stdin(Stdio::null());
        c
    }

    fn setup(&self) -> Output {
        self.pogue(&["--test-android-setup"]).output().unwrap()
    }

    /// What Pogue's update check says.
    fn outdated(&self) -> bool {
        match text(&run(&mut self.pogue(&["--test-android-outdated"]))).trim() {
            "Ok(true)" => true,
            "Ok(false)" => false,
            other => panic!("{other}"),
        }
    }

    /// As a Pogue that didn't need the translator yet left it, without.
    fn without_translator(&self) {
        let f = self.data("pogue/android/installed.json");
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert!(v["parts"].as_object_mut().unwrap().remove("addon/ndk").is_some() && v["ready"] == true);
        std::fs::write(&f, v.to_string()).unwrap();
        std::fs::remove_dir_all(self.data("waydroid-pogue/addons/ndk")).unwrap();
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/{p}")))
    }

    fn games(&self) -> String {
        String::from_utf8_lossy(&run(&mut self.pogue(&["--list-games"])).stdout).to_string()
    }

    fn calls(&self) -> String {
        std::fs::read_to_string(self.data("waydroid-pogue/calls")).unwrap_or_default()
    }

    fn game_file(&self, name: &str) -> String {
        let f = self.0.join(name);
        std::fs::write(&f, "x").unwrap();
        f.display().to_string()
    }

    fn wait(&self, what: &str, f: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(15);
        while !f() {
            assert!(Instant::now() < until, "waiting for {what}; calls:\n{}", self.calls());
            std::thread::sleep(Duration::from_millis(30));
        }
    }
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Serves `dir`, with ranges; the first answer for "system" stops halfway. The requests it got: path and Range.
fn serve(dir: PathBuf) -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let mut head = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            while r.read_line(&mut head).is_ok_and(|n| n > 2) {}
            let name = head.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let from: usize = head.lines().find_map(|l| l.strip_prefix("Range: bytes=")?.trim_end_matches('-').parse().ok()).unwrap_or(0);
            let first = !log.lock().unwrap().iter().any(|x: &String| x.starts_with(&format!("{name} ")));
            log.lock().unwrap().push(format!("{name} {from}"));
            let Ok(body) = std::fs::read(dir.join(&name)) else {
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            };
            let part = &body[from.min(body.len())..];
            let status = if from > 0 { "206 Partial Content" } else { "200 OK" };
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", part.len());
            let _ = s.write_all(if name == "system" && first { &part[..part.len() / 2] } else { part });
        }
    });
    (base, seen)
}

/// Releases with the small files that make each from the one before: the runtime and Android's images are updated by those, all
/// three together, also over a release that was skipped, and a cancelled one leaves what was there.
#[test]
fn updated_by_deltas() {
    use common::releases::{inside, noise, Releases};
    let (h, r) = (Home::new("deltas", ""), Releases::new());
    let mut before: Vec<Vec<u8>> = Vec::new();
    let files = [("runtime", "waydroid-pogue-x86_64.tar.xz"), ("system", "waydroid-pogue-system-x86_64.img.xz"), ("vendor", "waydroid-pogue-vendor-x86_64.img.xz")];
    let raw = |n: &str, v: usize| [noise(n.len() as u32, 1_500_000), format!("{n} {v}").into_bytes(), noise(3, 500_000)].concat();
    let mut lists = Vec::new();
    for v in 1..=4usize {
        let t = h.srv().join("t");
        h.script(&t.join("waydroid-pogue"), &format!("{FAKE}# version {v}\n"));
        std::fs::write(t.join("filler"), noise(1, 700_000)).unwrap();
        run(Command::new("tar").args(["--sort=name", "--mtime=@0", "-cJf"]).arg(h.srv().join("runtime")).arg("-C").arg(&t).arg("."));
        for n in ["system", "vendor"] {
            let at = h.srv().join(format!("{n}.raw"));
            std::fs::write(&at, raw(n, v)).unwrap();
            run(Command::new("sh").arg("-c").arg("xz -0 -c \"$1\" > \"$2\"").arg("sh").arg(&at).arg(h.srv().join(n)));
        }
        let now: Vec<Vec<u8>> = files.iter().map(|(n, _)| std::fs::read(h.srv().join(n)).unwrap()).collect();
        let (tag, last) = (format!("v{v}"), format!("v{}", v - 1));
        let mut list = format!("addon/ndk v1 {} 0 {}\n", sha256(&h.srv().join("ndk")), h.srv().join("ndk").display());
        for (i, (n, file)) in files.iter().enumerate() {
            let (at, sum) = r.publish("waydroid-pogue", &tag, file, &now[i], before.get(i).map(|b| (last.as_str(), &b[..])));
            list += &format!("{}{n} {tag} {sum} 0 {at}\n", inside(&now[i]));
        }
        lists.push(list);
        before = now;
    }
    let set_up = |v: usize| {
        std::fs::write(h.srv().join("list"), &lists[v - 1]).unwrap();
        run(h.pogue(&["--test-android-setup"]).env("POGUE_TEST_GITHUB", &r.base));
        for n in ["system", "vendor"] {
            assert!(std::fs::read(h.data(&format!("waydroid-pogue/images/{n}.img"))).unwrap() == raw(n, v), "{n} {v}");
        }
        let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(h.data("pogue/given/kept.json")).unwrap()).unwrap();
        for (n, _) in files {
            assert!(kept[format!("android/{n}")]["version"] == format!("v{v}") && kept[format!("android/{n}")]["contents"].is_string() == (v > 1), "{kept}");
        }
        // the three, the translator and the list: nothing of the work
        assert_eq!(std::fs::read_dir(h.data("pogue/given")).unwrap().count(), 5);
        assert_eq!(std::fs::read_dir(h.0.join(ours(".cache/pogue/android"))).unwrap().count(), 1);
        r.got()
    };
    assert!(set_up(1).iter().all(|f| f.ends_with(".xz")));
    let deltas = |v: usize| files.map(|(_, f)| format!("waydroid-pogue v{v}/{}.from-v{}.delta", f.trim_end_matches(".xz").trim_end_matches(".tar"), v - 1)).to_vec();
    assert_eq!(set_up(2), deltas(2));
    let sorted = |mut a: Vec<String>| { a.sort(); a };
    assert_eq!(sorted(set_up(4)), sorted([deltas(3), deltas(4)].concat()));
}

#[test]
fn set_up_play_and_uninstall() {
    let h = Home::new("all", "");
    let o = h.setup();
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(std::fs::read(h.data("waydroid-pogue/images/system.img")).unwrap(), "system 1 ".repeat(200_000).as_bytes());
    assert!(h.data("waydroid-pogue/addons/ndk").is_dir());
    // the list stays, and what was downloaded is kept as it came, for other computers
    assert_eq!(std::fs::read_dir(h.0.join(ours(".cache/pogue/android"))).unwrap().count(), 1);
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(h.0.join(ours(".local/share/pogue/given/kept.json"))).unwrap()).unwrap();
    let sha = kept["android/system"]["sha256"].as_str().unwrap();
    assert_eq!(pogue_arcade_protocol::update::sha256(&h.0.join(ours(".local/share/pogue/given")).join(sha)).unwrap().0, sha);

    // two games in one go, the second one not for this processor
    let (kye, bad) = (h.game_file("Kye.apk"), h.game_file("bad.xapk"));
    let o = h.pogue(&["--test-android-install", &kye, &bad]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("bad.xapk: it isn't made for this kind of processor"), "{}", text(&o));
    assert!(h.calls().trim_end().ends_with("stop --unused"), "Android is stopped after an install");
    let games = h.games();
    assert!(games.contains("android:com.test.Kye") && !games.contains("bad"), "{games}");
    let launcher = std::fs::read_to_string(h.data("applications/pogue-android-com-test-kye.desktop")).unwrap();
    assert!(launcher.contains("--run android:com.test.Kye") || launcher.contains("--run \"android:com.test.Kye\""), "{launcher}");

    // played without internet, then stopped as the library does; its menu has the player's language, name and picture
    let me = h.data("pogue/profile/me.png");
    std::fs::create_dir_all(me.parent().unwrap()).unwrap();
    std::fs::write(&me, "a picture").unwrap();
    std::fs::create_dir_all(h.0.join(ours(".config/pogue"))).unwrap();
    std::fs::write(h.0.join(ours(".config/pogue/settings.json")), serde_json::json!({ "language": "de", "gamertag": "Ana", "gamerpic": me }).to_string()).unwrap();
    let options = h.data("pogue/android/options.json");
    std::fs::write(&options, r#"{"com.test.Kye":{"block_net":true,"windowed":true}}"#).unwrap();
    let mut game = h.pogue(&["--run", "android:com.test.Kye", "--from-gui"]).spawn().unwrap();
    let running = h.data("waydroid-pogue/running");
    h.wait("the game to start", || running.exists());
    assert!(h.calls().contains("launch com.test.Kye --no-network --windowed"));
    let menu = std::fs::read_to_string(h.data("waydroid-pogue/menu")).unwrap();
    // (the game has no icon: its cover is the picture)
    let (before, after) = menu.split_once("POGUE_OVERLAY_ICON=").unwrap();
    let (cover, after) = after.split_once('\n').unwrap();
    assert_eq!((before, after), (format!("POGUE_OVERLAY_GAMERPIC={}\nPOGUE_OVERLAY_GAMERTAG=Ana\n", me.display()).as_str(), "POGUE_OVERLAY_LANGUAGE=de\n"));
    assert!(cover.contains("/covers/waydroid-") && std::path::Path::new(cover).is_file(), "{cover}");
    std::fs::remove_file(h.0.join(ours(".config/pogue/settings.json"))).unwrap();
    // another one can't start beside it, and says why
    let two = h.game_file("Two.apk");
    std::fs::write(h.data("waydroid-pogue/games/com.test.Two"), "Two").unwrap();
    assert!(!h.pogue(&["--run", "android:com.test.Two", "--from-gui"]).status().unwrap().success());
    let record = |k: &str| std::fs::read_to_string(h.data(&format!("pogue/play/android:com.test.{k}.json"))).unwrap();
    assert!(record("Two").contains("only one Android game can run at a time: close Kye first"), "{}", record("Two"));
    // an install waits for it
    let mut install = h.pogue(&["--test-android-install", &two]).stdout(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    assert!(install.try_wait().unwrap().is_none() && running.exists());
    run(&mut h.pogue(&["--stop", "android:com.test.Kye"]));
    assert!(game.wait().unwrap().success());
    assert!(!running.exists() && record("Kye").contains("\"last_stopped\": true"), "{}", record("Kye"));
    assert!(install.wait().unwrap().success());

    // from a full screen library: full screen, whatever its option says
    let mut game = h.pogue(&["--run", "android:com.test.Kye", "--from-gui"]).env("UWP_GUI_FULLSCREEN", "1").spawn().unwrap();
    h.wait("the game to start again", || running.exists());
    assert!(h.calls().trim_end().ends_with("launch com.test.Kye --no-network"), "{}", h.calls());
    run(&mut h.pogue(&["--stop", "android:com.test.Kye"]));
    assert!(game.wait().unwrap().success());

    // one that doesn't start: why, in the runtime's words
    std::fs::write(h.data("waydroid-pogue/games/com.test.broken"), "Broken").unwrap();
    assert!(!h.pogue(&["--run", "android:com.test.broken", "--from-gui"]).status().unwrap().success());
    assert!(record("broken").contains("it went wrong"));

    // uninstalled: the game, its record, its launcher and its options
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye"]));
    assert!(!h.games().contains("com.test.Kye"));
    assert!(!h.data("applications/pogue-android-com-test-kye.desktop").exists() && !h.data("pogue/play/android:com.test.Kye.json").exists());
    assert!(!std::fs::read_to_string(&options).unwrap().contains("Kye"));
}

/// Uninstalled without its saves, a game has them again once it is installed again, whatever version that is.
#[test]
fn saves_are_kept_for_the_next_time() {
    let h = Home::new("saves", "");
    assert!(h.setup().status.success());
    let kye = h.game_file("Kye.apk");
    let (save, kept) = (h.data("waydroid-pogue/saves/com.test.Kye"), h.data("pogue/android/kept"));
    let install = || run(&mut h.pogue(&["--test-android-install", &kye]));
    let play = |what: &str| {
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, what).unwrap();
    };
    let kept_files = || {
        let mut all: Vec<String> = std::fs::read_dir(&kept).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
        all.sort();
        all
    };
    install();
    play("level 9");
    // they can't be kept: nothing is uninstalled
    std::fs::write(h.data("waydroid-pogue/backup-fails"), "").unwrap();
    let o = h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("wasn't uninstalled") && h.games().contains("Kye") && kept_files().is_empty(), "{}", text(&o));
    std::fs::remove_file(h.data("waydroid-pogue/backup-fails")).unwrap();

    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
    assert!(!h.games().contains("Kye") && !save.exists() && kept_files() == ["com.test.Kye.zip"]);
    install();
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 9");
    assert_eq!(std::fs::read_to_string(h.data("waydroid-pogue/restored")).unwrap(), "apk/base.apk backup.json data/files/save obb/main.obb");
    assert!(kept_files().is_empty());
    // an update of a game that is there doesn't touch them
    play("level 10");
    install();
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 10");

    // those that couldn't be put back stay where they are tried again, and never come over newer ones
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
    std::fs::write(h.data("waydroid-pogue/restore-fails"), "").unwrap();
    let said = text(&install());
    assert!(said.contains("couldn't be put back") && kept_files() == ["com.test.Kye.failed", "com.test.Kye.zip"], "{said} {:?}", kept_files());
    std::fs::remove_file(h.data("waydroid-pogue/restore-fails")).unwrap();
    play("level 1");
    install();
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 1");
    // with its saves: those from before go too, and don't come at the next install
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye"]));
    assert_eq!(kept_files(), Vec::<String>::new());
    let trash = || std::fs::read_dir(h.data("Trash/files")).unwrap().count();
    assert_eq!(trash(), 2);
    install();
    assert!(!save.exists());
    play("level 10");

    // they failed, and the game was removed again: without having been played, the old ones are the ones that count...
    let fail = |play_it: bool| {
        run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
        std::fs::write(h.data("waydroid-pogue/restore-fails"), "").unwrap();
        install();
        std::fs::remove_file(h.data("waydroid-pogue/restore-fails")).unwrap();
        play("level 2");
        if play_it {
            std::fs::create_dir_all(h.data("pogue/play")).unwrap();
            std::fs::write(h.data("pogue/play/android:com.test.Kye.json"), "{\"seconds\":60}").unwrap();
        }
        run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
        install();
    };
    fail(false);
    assert_eq!((std::fs::read_to_string(&save).unwrap(), kept_files()), ("level 10".to_string(), vec!["com.test.Kye-2.zip".to_string()]));
    // ... and after that the newer ones. Neither is lost
    fail(true);
    assert_eq!((std::fs::read_to_string(&save).unwrap(), kept_files()), ("level 2".to_string(), vec!["com.test.Kye-2.zip".to_string(), "com.test.Kye-3.zip".to_string()]));
    // and with them: nothing is kept, also of those set aside, but another game's
    std::fs::write(kept.join("com.test.Kye2.zip"), "").unwrap();
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye"]));
    install();
    assert!(!save.exists() && kept_files() == ["com.test.Kye2.zip"]);
    assert_eq!(trash(), 5);
}

/// An uninstall that fails, and one without saves.
#[test]
fn kept_saves_without_strays() {
    let h = Home::new("strays", "");
    assert!(h.setup().status.success());
    let kye = h.game_file("Kye.apk");
    let (save, kept) = (h.data("waydroid-pogue/saves/com.test.Kye"), h.data("pogue/android/kept"));
    let install = || text(&run(&mut h.pogue(&["--test-android-install", &kye])));
    let flag = |n: &str, on: bool| {
        let f = h.data(&format!("waydroid-pogue/{n}"));
        if on { std::fs::write(f, "").unwrap() } else { std::fs::remove_file(f).unwrap() }
    };
    let play = |what: &str| {
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, what).unwrap();
    };
    let files = |d: &Path| {
        let mut all: Vec<(String, Vec<u8>)> = std::fs::read_dir(d).into_iter().flatten().flatten()
            .map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read(e.path()).unwrap())).collect();
        all.sort();
        all
    };
    let names = |d: &Path| files(d).into_iter().map(|f| f.0).collect::<Vec<_>>();
    let remove = |keep: bool| {
        let mut args = vec!["--test-android-remove", "android:com.test.Kye"];
        args.extend(keep.then_some("--keep"));
        h.pogue(&args).output().unwrap()
    };
    let trash = h.data("Trash/files");
    // the uninstall fails: the copy goes again, and no second one comes of it
    install();
    play("level 9");
    flag("uninstall-fails", true);
    for keep in [true, false, true] {
        assert!(!remove(keep).status.success());
        assert!(save.exists() && names(&kept).is_empty() && names(&trash).is_empty() && names(&h.data("Trash/info")).is_empty(), "{:?} {:?}", names(&kept), names(&trash));
    }
    // it got as far as the saves: the copy is the only one
    flag("half-gone", true);
    assert!(!remove(true).status.success());
    assert!(!save.exists());
    assert_eq!(names(&kept), ["com.test.Kye.zip"]);
    flag("half-gone", false);
    flag("uninstall-fails", false);
    // without any saves now, nothing new is kept, and those from before are still there for the next install
    let was = files(&kept);
    assert!(remove(true).status.success());
    assert_eq!(files(&kept), was);

    // they can't be put back, and it is removed again without having been played: no copy of nothing
    flag("restore-fails", true);
    install();
    assert!(remove(true).status.success());
    assert_eq!(names(&kept), ["com.test.Kye.failed", "com.test.Kye.zip"]);
    // an uninstall that fails leaves the older ones and their mark as they were
    install();
    play("level 1");
    std::fs::create_dir_all(h.data("pogue/play")).unwrap();
    std::fs::write(h.data("pogue/play/android:com.test.Kye.json"), "{\"seconds\":60}").unwrap();
    let was = files(&kept);
    flag("uninstall-fails", true);
    for keep in [true, false] {
        assert!(!remove(keep).status.success());
        assert!(files(&kept) == was && names(&trash).is_empty(), "{:?}", names(&kept));
    }
    flag("uninstall-fails", false);
    flag("restore-fails", false);
}

/// A kept file that is damaged is the one that is named, and it stays.
#[test]
fn a_damaged_file_of_saves() {
    let h = Home::new("damaged", "");
    assert!(h.setup().status.success());
    let kept = h.data("pogue/android/kept/com.test.Kye.zip");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::write(&kept, "damaged").unwrap();
    let said = text(&run(&mut h.pogue(&["--test-android-install", &h.game_file("Kye.apk")])));
    assert!(said.contains("couldn't be put back") && said.contains(&format!(": {}: ", kept.display())) && !said.contains("Kye.both: "), "{said}");
    assert_eq!(std::fs::read(&kept).unwrap(), b"damaged");
}

#[test]
fn downloads_carry_on_and_update() {
    let h = Home::new("net", "");
    let (base, seen) = serve(h.srv());
    h.publish("1", &base);
    let o = h.setup();
    assert!(o.status.success(), "{}", text(&o));
    let system: Vec<String> = seen.lock().unwrap().iter().filter(|r| r.starts_with("system ")).cloned().collect();
    assert!(system.len() == 2 && system[0] == "system 0" && system[1] != "system 0", "carried on from the middle: {system:?}");
    // nothing new: nothing downloaded
    seen.lock().unwrap().clear();
    assert!(h.setup().status.success());
    assert!(seen.lock().unwrap().is_empty(), "{:?}", seen.lock().unwrap());
    // set up without the translator, by an older Pogue: the update check finds it missing, and only that is downloaded
    assert!(!h.outdated());
    h.without_translator();
    assert!(h.outdated() && h.setup().status.success() && !h.outdated());
    assert_eq!(*seen.lock().unwrap(), ["ndk 0"]);
    assert!(h.data("waydroid-pogue/addons/ndk").is_dir());
    // a newer version of everything
    h.publish("2", &base);
    assert!(h.outdated());
    assert!(h.setup().status.success());
    assert!(std::fs::read_to_string(h.data("pogue/android/runtime/waydroid-pogue")).unwrap().ends_with("# version 2\n"));
    assert!(std::fs::read(h.data("waydroid-pogue/images/vendor.img")).unwrap().starts_with(b"vendor 2"));
    assert!(seen.lock().unwrap().contains(&"ndk 0".to_string()) && !seen.lock().unwrap().iter().any(|r| r.starts_with("houdini")));
}

/// A translator in the way that can't be deleted (as one of root's): the new one still gets its place, the others stay.
#[test]
fn an_add_on_that_cant_be_deleted_is_set_aside() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("stuck", "");
    let (base, _) = serve(h.srv());
    h.publish("1", &base);
    let addons = h.data("waydroid-pogue/addons");
    let stuck = |yes: bool, all: &Path| {
        for d in ["ndk/root", "ndk"] {
            let _ = std::fs::set_permissions(all.join(d), std::fs::Permissions::from_mode(if yes { 0o555 } else { 0o755 }));
        }
    };
    std::fs::create_dir_all(addons.join("ndk/root")).unwrap();
    std::fs::write(addons.join("ndk/root/old"), "old").unwrap();
    std::fs::create_dir_all(addons.join("other/root")).unwrap();
    stuck(true, &addons);
    // (root can delete anything)
    let root = std::fs::write(addons.join("ndk/root/new"), "").is_ok();
    let o = h.setup();
    let aside = h.data("waydroid-pogue/addons.old.1");
    assert!(root || aside.join("ndk/root/old").is_file());
    stuck(false, &aside);
    stuck(false, &addons);
    assert!(o.status.success(), "{}", text(&o));
    assert!(addons.join("ndk").is_dir() && !addons.join("ndk/root/old").exists() && addons.join("other/root").is_dir());
    assert!(!h.outdated());
}

/// A crash is told whenever it comes, with what helps, and the time played counts; other endings aren't one.
#[test]
fn crashes_are_explained() {
    let h = Home::new("crash", "");
    assert!(h.setup().status.success());
    let home = h.data("waydroid-pogue");
    std::fs::create_dir_all(home.join("games")).unwrap();
    let games = ["crash", "crash.webview"].map(|g| format!("com.test.{g}"));
    for g in &games {
        std::fs::write(home.join("games").join(g), "Crash").unwrap();
    }
    let record = |g: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(h.data(&format!("pogue/play/android:{g}.json"))).unwrap()).unwrap()
    };
    let play = |g: &str| h.pogue(&["--run", &format!("android:{g}"), "--from-gui"]).stderr(Stdio::null()).spawn().unwrap();
    std::fs::write(home.join("crash-why"), ": it needs WebView").unwrap();
    assert!(!play(&games[1]).wait().unwrap().success());
    let r = record(&games[1]);
    assert!(r["last_error"].as_str().unwrap().contains("what Android games run on is incomplete"), "{r}");
    // later than the 20 seconds a game has to get going
    std::fs::remove_file(home.join("crash-why")).unwrap();
    std::fs::write(home.join("crash-after"), "21").unwrap();
    assert!(!play(&games[0]).wait().unwrap().success());
    let r = record(&games[0]);
    assert!(r["last_error"] == "it crashed" && r["seconds"].as_u64().unwrap() >= 20 && r["last_good"].is_null(), "{r}");
    // stopped by the player: no crash to tell of, even if the game falls over then
    std::fs::write(home.join("crash-after"), "3").unwrap();
    let mut game = play(&games[0]);
    let running = home.join("running");
    h.wait("the game to start", || running.exists());
    run(&mut h.pogue(&["--stop", &format!("android:{}", games[0])]));
    game.wait().unwrap();
    let r = record(&games[0]);
    assert!(r["last_error"].is_null() && r["last_stopped"] == true, "{r}");
}

/// A new runtime doesn't start with old images: an update that fails, however late, leaves all of the old version.
#[test]
fn an_update_is_all_or_nothing() {
    let h = Home::new("whole", "");
    assert!(h.setup().status.success());
    h.publish("2", "");
    // the last image downloads whole, but can't be unpacked
    let list = std::fs::read_to_string(h.srv().join("list")).unwrap();
    let (vendor, was) = (h.srv().join("vendor"), sha256(&h.srv().join("vendor")));
    let whole = std::fs::read(&vendor).unwrap();
    std::fs::write(&vendor, &whole[..whole.len() / 2]).unwrap();
    std::fs::write(h.srv().join("list"), list.replace(&was, &sha256(&vendor))).unwrap();
    let o = h.setup();
    assert!(!o.status.success() && text(&o).contains("couldn't unpack"), "{}", text(&o));
    let runtime = || std::fs::read_to_string(h.data("pogue/android/runtime/waydroid-pogue")).unwrap();
    let image = |n: &str| std::fs::read(h.data(&format!("waydroid-pogue/images/{n}.img"))).unwrap();
    assert!(runtime().ends_with("# version 1\n") && image("system").starts_with(b"system 1") && image("vendor").starts_with(b"vendor 1"));
    assert_eq!(std::fs::read_dir(h.data("waydroid-pogue/images")).unwrap().count(), 2, "nothing half unpacked stays");
    // and the next one goes through
    h.publish("2", "");
    assert!(h.setup().status.success());
    assert!(runtime().ends_with("# version 2\n") && image("system").starts_with(b"system 2") && image("vendor").starts_with(b"vendor 2"));
}

#[test]
fn games_from_before_the_list_of_them_are_found_once() {
    let h = Home::new("before", "");
    std::fs::create_dir_all(h.data("waydroid-pogue/data")).unwrap();
    assert!(h.setup().status.success());
    // (after that it is only asked what it can do)
    assert!(h.calls().contains("apps --refresh\nstop --unused\nversion"), "{}", h.calls());
    let n = h.calls().matches("--refresh").count();
    assert!(h.setup().status.success());
    assert_eq!(h.calls().matches("--refresh").count(), n);
}

#[test]
fn a_wrong_file_is_never_used() {
    let h = Home::new("sha", "");
    std::fs::write(h.srv().join("vendor"), "something else").unwrap();
    let o = h.setup();
    assert!(!o.status.success() && text(&o).contains("couldn't download vendor"), "{}", text(&o));
    assert!(!h.data("waydroid-pogue/images").exists() && h.games().trim().is_empty());
}

#[test]
fn the_offline_installers_files_need_no_internet() {
    let h = Home::new("offline", "");
    let cache = h.0.join(ours(".cache/pogue/android"));
    std::fs::create_dir_all(&cache).unwrap();
    let list = std::fs::read_to_string(h.srv().join("list")).unwrap().replace(&h.srv().display().to_string(), "/nowhere");
    std::fs::write(cache.join("downloads_waydroid.txt"), &list).unwrap();
    for n in ["runtime", "system", "vendor", "ndk", "houdini"] {
        let f = h.srv().join(n);
        std::fs::rename(&f, cache.join(sha256(&f))).unwrap();
    }
    std::fs::remove_file(h.srv().join("list")).unwrap();
    let translator = std::fs::read_dir(&cache).unwrap().flatten().map(|e| e.path()).find(|p| std::fs::read(p).unwrap().starts_with(b"ndk")).unwrap();
    let kept = std::fs::read(&translator).unwrap();
    // this computer's own translator is asked for by the script, whatever its processor
    let o = h.setup();
    assert!(o.status.success(), "{}", text(&o));
    // nor does what an older set-up lacks
    h.without_translator();
    std::fs::write(&translator, kept).unwrap();
    assert!(h.outdated() && h.setup().status.success());
    assert!(h.data("waydroid-pogue/addons/ndk").is_dir());
}

/// Android runs whole, so the others are kept from the internet by name before one is played, and only what Pogue did is taken back.
#[test]
fn the_others_dont_go_online() {
    let h = Home::new("others", "");
    assert!(h.setup().status.success());
    let files = ["crash", "quiet", "near", "crash_mine"].map(|g| h.game_file(&format!("{g}.apk")));
    run(&mut h.pogue(&[vec!["--test-android-install"], files.iter().map(String::as_str).collect()].concat()));
    // nothing goes online while they are installed
    let calls = h.calls();
    let lines: Vec<&str> = calls.lines().collect();
    assert!((1..lines.len()).all(|i| !lines[i].starts_with("install ") || lines[i - 1] == "start --no-network"), "{calls}");
    let (home, options) = (h.data("waydroid-pogue"), h.data("pogue/android/options.json"));
    std::fs::write(home.join("crash-after"), "0").unwrap();
    // what a start called, the last of it being the game's
    let play = |g: &str| -> Vec<String> {
        let before = h.calls().len();
        h.pogue(&["--run", &format!("android:com.test.{g}"), "--from-gui"]).output().unwrap();
        h.calls()[before..].lines().filter(|l| l.contains("net ") || l.starts_with("launch") || l.starts_with("packages")).map(str::to_string).collect()
    };
    let is = |g: &str| std::fs::read_to_string(home.join(format!("access/com.test.{g}"))).unwrap_or("default".into()).trim().to_string();
    let limit = |quiet: &str, near: &str| std::fs::write(&options, format!(r#"{{"com.test.quiet":{quiet},"com.test.near":{near},"com.test.crash_mine":{{"net":"lan"}}}}"#)).unwrap();
    // nothing is limited: nothing is looked up
    assert_eq!(play("crash"), ["launch com.test.crash"]);
    // the player told the runtime about two of them
    std::fs::create_dir_all(home.join("access")).unwrap();
    std::fs::write(home.join("access/com.test.crash_mine"), "disabled").unwrap();
    std::fs::write(home.join("access/com.test.near"), "enabled").unwrap();
    limit(r#"{"block_net":true}"#, r#"{"net":"lan"}"#);
    assert_eq!(play("crash"), ["packages --json", "disablenet com.test.near", "disablenet com.test.quiet", "launch com.test.crash"]);
    assert_eq!(play("crash"), ["packages --json", "launch com.test.crash"]);
    // that counts for more than the local network here
    assert_eq!(play("crash_mine"), ["packages --json", "launch com.test.crash_mine --no-network"]);
    // allowed again: as they were, and the player's own stays
    std::fs::write(&options, "{}").unwrap();
    assert_eq!(play("crash"), ["packages --json", "enablenet com.test.near", "defaultnet com.test.quiet", "launch com.test.crash"]);
    assert_eq!([is("near"), is("quiet"), is("crash_mine")], ["enabled", "default", "disabled"]);
    // one whose options can't be read
    limit(r#"{"windowed":"often"}"#, "{}");
    assert_eq!(play("crash"), ["packages --json", "disablenet com.test.quiet", "launch com.test.crash"]);
    // by the setting for Android
    std::fs::create_dir_all(h.0.join(ours(".config/pogue"))).unwrap();
    std::fs::write(h.0.join(ours(".config/pogue/settings.json")), r#"{"runners_net":{"android":"none"}}"#).unwrap();
    std::fs::write(&options, r#"{"com.test.crash":{"net":"internet"}}"#).unwrap();
    assert_eq!(play("crash"), ["packages --json", "disablenet com.test.near", "launch com.test.crash"]);
    // it can't be done: none is played online, and one without a network is
    std::fs::write(&options, "{}").unwrap();
    std::fs::remove_file(home.join("access/com.test.quiet")).unwrap();
    std::fs::write(home.join("names-fail"), "").unwrap();
    assert_eq!(play("crash").last().unwrap(), "launch com.test.crash --no-network");
    std::fs::write(&options, r#"{"com.test.crash":{"net":"internet"}}"#).unwrap();
    assert!(!play("crash").iter().any(|l| l.starts_with("launch")));
    let record = std::fs::read_to_string(h.data("pogue/play/android:com.test.crash.json")).unwrap();
    assert!(record.contains("couldn't be kept from it"), "{record}");
    // one from before this
    std::fs::write(home.join("older"), "").unwrap();
    assert_eq!(play("crash"), ["launch com.test.crash"]);
}

#[test]
fn what_a_game_reaches() {
    let h = Home::new("network", "");
    assert!(h.setup().status.success());
    run(&mut h.pogue(&["--test-android-install", &h.game_file("crash.apk")]));
    std::fs::create_dir_all(h.0.join(ours(".config/pogue"))).unwrap();
    let settings = |net: &str| std::fs::write(h.0.join(ours(".config/pogue/settings.json")), format!(r#"{{"games_net":"{net}"}}"#)).unwrap();
    let own = |text: &str| std::fs::write(h.data("pogue/android/options.json"), format!(r#"{{"com.test.crash":{text}}}"#)).unwrap();
    std::fs::write(h.data("waydroid-pogue/crash-after"), "0").unwrap();
    // how it was started, or nothing
    let play = || {
        let before = h.calls().len();
        h.pogue(&["--run", "android:com.test.crash", "--from-gui"]).output().unwrap();
        h.calls()[before..].lines().find_map(|l| l.strip_prefix("launch com.test.crash")).map(|l| l.trim().to_string())
    };
    assert_eq!(play().as_deref(), Some(""));
    settings("lan");
    assert_eq!(play().as_deref(), Some("--local-network"));
    own(r#"{"block_net":false,"windowed":true}"#);
    assert_eq!(play().as_deref(), Some("--local-network --windowed"));
    own(r#"{"block_net":true}"#);
    assert_eq!(play().as_deref(), Some("--no-network"));
    own(r#"{"net":"internet"}"#);
    assert_eq!(play().as_deref(), Some(""));
    // Android's own setting comes before the one for all games, and after the game's
    std::fs::write(h.0.join(ours(".config/pogue/settings.json")), r#"{"games_net":"lan","runners_net":{"android":"none"}}"#).unwrap();
    assert_eq!(play().as_deref(), Some(""));
    own("{}");
    assert_eq!(play().as_deref(), Some("--no-network"));
    // options that can't be read may have kept it from the network
    for bad in [r#"{"windowed":"often"}"#, r#"{"net":"lan""#] {
        own(bad);
        assert_eq!(play(), None);
        let record = std::fs::read_to_string(h.data("pogue/play/android:com.test.crash.json")).unwrap();
        assert!(record.contains("can't read this game's options"), "{record}");
    }
    // the internet and nothing local: only with one that says it can, and the game isn't kept out by name
    settings("internet");
    own(r#"{"net":"none","net_level":"remote","block_net":true}"#);
    assert_eq!(play().as_deref(), Some("--internet-only"));
    assert!(!h.data("waydroid-pogue/access/com.test.crash").exists());
    std::fs::write(h.data("waydroid-pogue/older"), "").unwrap();
    assert_eq!(play(), None);
    let record = std::fs::read_to_string(h.data("pogue/play/android:com.test.crash.json")).unwrap();
    assert!(record.contains("can't limit a game to \\\"Internet only, no local\\\" yet"), "{record}");
    std::fs::remove_file(h.data("waydroid-pogue/older")).unwrap();
    settings("lan");
    own(r#"{"net":"internet"}"#);
    // one that doesn't know the option isn't started at all with it
    std::fs::write(h.data("waydroid-pogue/old"), "").unwrap();
    assert_eq!(play().as_deref(), Some(""));
    own("{}");
    assert_eq!(play(), None);
    let record = std::fs::read_to_string(h.data("pogue/play/android:com.test.crash.json")).unwrap();
    assert!(record.contains("can't limit a game to \\\"Local network only\\\" yet"), "{record}");
}

/// The list of installed games can't be read as an update of a game is installed, and saves from before still wait: they never
/// come over the newer ones.
#[test]
fn a_list_of_games_that_fails() {
    let h = Home::new("list", "");
    assert!(h.setup().status.success());
    let kye = h.game_file("Kye.apk");
    let install = || h.pogue(&["--test-android-install", &kye]).output().unwrap();
    let save = h.data("waydroid-pogue/saves/com.test.Kye");
    let play = |t: &str| {
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, t).unwrap();
    };
    let old_ones_wait = || {
        install();
        play("old");
        run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
        std::fs::write(h.data("waydroid-pogue/restore-fails"), "").unwrap();
        install();
        std::fs::remove_file(h.data("waydroid-pogue/restore-fails")).unwrap();
        play("months of playing");
    };
    old_ones_wait();
    let found = Command::new("find").arg(h.data("pogue")).args(["-name", "waydroid-pogue", "-type", "f"]).output().unwrap();
    let program = String::from_utf8_lossy(&found.stdout).lines().next().unwrap().to_string();
    let was = std::fs::read_to_string(&program).unwrap();
    std::fs::write(&program, was.replace("  apps) [", "  apps) exit 1; [")).unwrap();
    let o = install();
    assert!(!o.status.success(), "{}", text(&o));
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "months of playing");
    // the list says that it isn't there, and is wrong: what the game has now counts, and the old ones are set aside
    std::fs::write(&program, was.replace("  apps) [", "  apps) [ -f \"$H/late\" ] || { touch \"$H/late\"; echo '[]'; exit; }; [")).unwrap();
    let said = text(&install());
    assert!(said.contains("has saves already") && said.contains("com.test.Kye-2.zip"), "{said}");
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "months of playing");
    assert!(h.data("pogue/android/kept/com.test.Kye-2.zip").is_file() && !h.data("pogue/android/kept/com.test.Kye.zip").exists());
}

/// Uninstalled with its saves: they are in the Trash first, in a file that the next install takes once it is put back.
#[test]
fn saves_in_the_trash() {
    let h = Home::new("trash", "");
    assert!(h.setup().status.success());
    let kye = h.game_file("Kye.apk");
    let save = h.data("waydroid-pogue/saves/com.test.Kye");
    run(&mut h.pogue(&["--test-android-install", &kye]));
    // a game without any: nothing is put there
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye"]));
    assert!(!h.data("Trash/files").exists());
    run(&mut h.pogue(&["--test-android-install", &kye]));
    std::fs::create_dir_all(save.parent().unwrap()).unwrap();
    std::fs::write(&save, "level 9").unwrap();
    // it can't be put there: the game stays, with its saves
    std::fs::write(h.data("Trash"), "").unwrap();
    let o = h.pogue(&["--test-android-remove", "android:com.test.Kye"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("wasn't uninstalled") && h.games().contains("Kye"), "{}", text(&o));
    let kept = h.data("pogue/android/kept/com.test.Kye.zip");
    assert!(save.exists() && !kept.exists());
    std::fs::remove_file(h.data("Trash")).unwrap();
    run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye"]));
    assert!(!h.games().contains("Kye") && !save.exists() && !kept.exists());
    let about = std::fs::read_to_string(h.data("Trash/info/com.test.Kye.zip.trashinfo")).unwrap();
    assert!(about.contains(&format!("\nPath={}\n", kept.display())), "{about}");
    std::fs::rename(h.data("Trash/files/com.test.Kye.zip"), &kept).unwrap();
    run(&mut h.pogue(&["--test-android-install", &kye]));
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 9");
}

/// What a runtime says that has all a double click needs.
const CAN: &str = r#","about","window","icons","stop-unused""#;

impl Home {
    /// A computer with such a runtime, set up for Android games.
    fn with_a_window(name: &str) -> Home {
        let h = Home::new(name, "");
        std::fs::create_dir_all(h.data("waydroid-pogue")).unwrap();
        h.say("can", CAN);
        assert!(h.setup().status.success());
        h
    }

    fn say(&self, file: &str, text: &str) {
        std::fs::write(self.data("waydroid-pogue").join(file), text).unwrap();
    }

    fn unsay(&self, file: &str) {
        std::fs::remove_file(self.data("waydroid-pogue").join(file)).unwrap();
    }

    fn unsay_if_there(&self, file: &str) {
        let _ = std::fs::remove_file(self.data("waydroid-pogue").join(file));
    }

    /// Everything the window has shown so far.
    fn window(&self) -> String {
        std::fs::read_to_string(self.data("waydroid-pogue/window")).unwrap_or_default()
    }

    /// A file opened with a double click.
    fn open(&self, file: &str) -> Command {
        self.pogue(&["--android", file])
    }

    /// It plays: then it is stopped as in the library, and ends without an error.
    fn plays(&self, c: &mut Command, game: &str) {
        let mut opened = c.spawn().unwrap();
        self.wait("the game to start", || self.data("waydroid-pogue/running").exists());
        run(&mut self.pogue(&["--stop", &format!("android:{game}")]));
        assert!(opened.wait().unwrap().success());
    }

    fn times(&self, call: &str) -> usize {
        self.calls().lines().filter(|l| l.starts_with(call)).count()
    }
}

/// A game's file opened in a file manager: the game is added as in the library, played, and the next time played at once.
#[test]
fn opened_from_a_file_manager() {
    let h = Home::with_a_window("open");
    let kye = h.game_file("Kye.apk");
    let mut game = h.open(&kye).spawn().unwrap();
    h.wait("the game", || h.data("waydroid-pogue/running").exists());
    h.wait("the window to go", || h.window().ends_with("over\n"));
    let window = h.window();
    assert!(window.contains(r#""text":"Installing the game…","title":"Kye.apk""#) && window.contains("Starting Kye…"), "{window}");
    assert!(h.games().contains("android:com.test.Kye"));
    assert!(h.data("applications/pogue-android-com-test-kye.desktop").exists());
    // once more while it is played: that is all there is to do
    assert!(h.open(&kye).status().unwrap().success());
    assert!(game.try_wait().unwrap().is_none() && h.times("launch") == 1);
    run(&mut h.pogue(&["--stop", "android:com.test.Kye"]));
    assert!(game.wait().unwrap().success());
    let record = std::fs::read_to_string(h.data("pogue/play/android:com.test.Kye.json")).unwrap();
    assert!(record.contains("\"last_stopped\": true") && record.contains("\"sessions\": 1"), "{record}");

    // the runtime knows that all of it was Pogue's
    assert!(!h.data("waydroid-pogue/by-others").exists() && h.times("launch") == 1);

    // the same version, or an older one than is installed: played without a window. (By an address, as some programs give it)
    h.unsay("window");
    h.plays(&mut h.open(&format!("file://{kye}")), "com.test.Kye");
    h.say("plan", "keep");
    h.plays(&mut h.open(&kye), "com.test.Kye");
    assert!(h.window().is_empty() && h.times("install") == 1 && h.times("launch") == 3, "{}", h.calls());

    // a newer one
    h.say("plan", "update");
    h.plays(&mut h.open(&kye), "com.test.Kye");
    assert!(h.window().contains("Updating the game. Its saves stay…") && h.times("install") == 2, "{}", h.window());

    // one that can't update it: nothing is done
    for (plan, why) in [("other-makers", "signed by somebody else"), ("unsigned", "isn't signed")] {
        h.say("plan", plan);
        let o = h.open(&kye).output().unwrap();
        assert!(o.status.code() == Some(1) && text(&o).contains(why) && text(&o).contains("Kye wasn't updated"), "{}", text(&o));
    }
    assert!(h.times("install") == 2 && h.times("launch") == 4);

    // one that can't be installed: said in the window. And one that is gone
    h.unsay("window");
    assert_eq!(h.open(&h.game_file("bad.apk")).status().unwrap().code(), Some(1));
    assert!(h.window().contains("it isn't made for this kind of processor") && h.window().contains(r#""buttons":["Close"]"#) && h.window().contains("bad.apk wasn't installed"), "{}", h.window());
    let o = h.open("/nowhere/Kye.apk").output().unwrap();
    assert!(o.status.code() == Some(1) && text(&o).contains("isn't there any more"), "{}", text(&o));
}

/// The window closed, or Cancel: what is being done ends, without an error.
#[test]
fn an_opened_file_can_be_cancelled() {
    let h = Home::with_a_window("cancel");
    let kye = h.game_file("Kye.apk");
    h.say("slow", "");
    h.say("close-at", "Installing the game");
    assert!(h.open(&kye).status().unwrap().success());
    assert!(h.calls().trim_end().ends_with("stop --unused") && h.times("launch") == 0 && h.games().is_empty(), "{}", h.calls());
    // while it starts
    h.unsay("slow");
    h.say("close-at", "Starting");
    assert!(h.open(&kye).status().unwrap().success());
    assert!(!h.data("waydroid-pogue/running").exists() && h.window().lines().all(|l| !l.contains("Close")), "{}", h.window());

    // the computer has to be set up first: no, yes, and a password that isn't given
    h.unsay("close-at");
    let root = |ends: &str| h.script(&h.0.join("bin/pkexec"), &format!("#!/bin/sh\n{ends}\nexport WAYDROID_POGUE_HOME='{}'\nexec \"$@\"\n", h.data("waydroid-pogue").display()));
    h.say("setup", "\"binder\"");
    h.unsay("window");
    h.say("press", "1");
    let launched = h.times("launch");
    assert!(h.open(&kye).status().unwrap().success());
    assert!(h.window().contains("One more step for Android games") && h.window().contains("(binder)") && h.times("setup") == 0, "{}", h.window());
    h.say("press", "0");
    root("exit 126");
    assert_eq!(h.open(&kye).status().unwrap().code(), Some(1));
    assert!(h.window().contains("wasn't allowed to be set up") && h.times("launch") == launched, "{}", h.window());
    root("");
    h.plays(&mut h.open(&kye), "com.test.Kye");
    assert!(h.times("setup") == 1 && h.times("launch") == launched + 1);
}

/// The window closed while the saves from before are put back: that is done to its end, and the player hears of what went wrong.
#[test]
fn saves_are_put_back_though_the_window_is_closed() {
    let h = Home::with_a_window("put-back");
    let kye = h.game_file("Kye.apk");
    let save = h.data("waydroid-pogue/saves/com.test.Kye");
    run(&mut h.pogue(&["--test-android-install", &kye]));
    std::fs::create_dir_all(save.parent().unwrap()).unwrap();
    std::fs::write(&save, "level 9").unwrap();
    let remove = || run(&mut h.pogue(&["--test-android-remove", "android:com.test.Kye", "--keep"]));
    h.say("close-at", "Putting back");
    h.say("slow-restore", "");
    remove();
    assert!(!save.exists());
    assert!(h.open(&kye).status().unwrap().success());
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 9");
    assert!(h.times("window") == 1 && h.times("launch") == 0, "{}", h.window());

    remove();
    h.say("restore-fails", "");
    assert!(h.open(&kye).status().unwrap().success());
    let last = h.window().lines().rev().find(|l| l.starts_with('{')).unwrap().to_string();
    assert!(last.contains("its saves from before couldn't be put back") && last.contains(r#""buttons":["Close"]"#), "{last}");
    assert!(h.times("window") == 3 && h.times("launch") == 0 && h.data("pogue/android/kept/com.test.Kye.zip").exists(), "{}", h.calls());
}

/// A file whose name isn't UTF-8, by itself and as an address.
#[test]
fn a_name_that_is_no_text() {
    use std::os::unix::ffi::OsStrExt;
    let h = Home::with_a_window("name");
    let file = h.0.join(std::ffi::OsStr::from_bytes(b"K\xffe.apk"));
    std::fs::write(&file, "x").unwrap();
    h.plays(h.pogue(&["--android"]).arg(&file), "com.test.game");
    h.plays(&mut h.open(&format!("file://{}/K%FFe.apk", h.0.display())), "com.test.game");
    assert!(h.times("install") == 1 && h.times("about") == 2 && h.times("launch") == 2, "{}", h.calls());
    assert!(h.calls().lines().filter(|l| l.starts_with("about") || l.starts_with("install")).all(|l| l.ends_with("/game.apk")), "{}", h.calls());
    let left: Vec<_> = std::fs::read_dir(h.0.join(ours(".cache/pogue/android"))).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with("file-")).collect();
    assert!(left.is_empty() && file.is_file(), "{left:?}");
}

/// Stopped before the game is on the screen: what starts it is asked to end, and nothing is left running.
#[test]
fn stopped_while_it_starts() {
    let h = Home::with_a_window("starting");
    let kye = h.game_file("Kye.apk");
    run(&mut h.pogue(&["--test-android-install", &kye]));
    h.say("slow-start", "");
    let mut game = h.pogue(&["--run", "android:com.test.Kye", "--from-gui"]).spawn().unwrap();
    h.wait("the start", || h.times("launch") == 1);
    std::thread::sleep(Duration::from_millis(300));
    run(&mut h.pogue(&["--stop", "android:com.test.Kye"]));
    assert!(game.wait().unwrap().success());
    assert!(h.calls().contains("launch com.test.Kye") && h.calls().trim_end().ends_with("asked to end") && !h.data("waydroid-pogue/running").exists(), "{}", h.calls());

    // the window closed as the last thing before the start: it isn't started at all
    std::fs::remove_file(h.data("waydroid-pogue/slow-start")).unwrap();
    h.say("plan", "update");
    h.say("slow", "");
    let mut opened = h.open(&kye).spawn().unwrap();
    h.wait("the install", || h.times("install") == 2);
    h.say("close-at", "Starting");
    assert!(opened.wait().unwrap().success());
    assert!(h.window().contains("Starting Kye…") && !h.data("waydroid-pogue/running").exists(), "{}", h.calls());
}

/// While the player reads what went wrong, the file can be opened again.
#[test]
fn opened_again_while_an_error_is_read() {
    let h = Home::with_a_window("again");
    h.say("unread", "");
    // (one that can't be installed, and one that fails as it starts)
    for (file, call) in [("bad.apk", "install"), ("broken.apk", "launch")] {
        let file = h.game_file(file);
        h.unsay_if_there("window");
        let why = if call == "install" { "wasn't installed" } else { "didn't run" };
        let mut first = h.open(&file).spawn().unwrap();
        h.wait("the first error", || h.window().contains(why));
        // (the second time the game that fails is there already, and would be played without a window)
        h.say("plan", "update");
        let mut second = h.open(&file).spawn().unwrap();
        h.wait("the second error", || h.window().matches(why).count() == 2);
        assert!(first.try_wait().unwrap().is_none() && second.try_wait().unwrap().is_none() && h.times(call) >= 2, "{}", h.calls());
        h.unsay("unread");
        assert!(first.wait().unwrap().code() == Some(1) && second.wait().unwrap().code() == Some(1));
        h.say("unread", "");
    }
}

/// The first Android game, before anything of Android is there, opened twice by an impatient player.
#[test]
fn the_first_file_opened_twice() {
    let h = Home::new("twice", "");
    std::fs::create_dir_all(h.data("waydroid-pogue")).unwrap();
    h.say("can", CAN);
    let kye = h.game_file("Kye.apk");
    // (what the question's Download starts)
    let mut both = [(); 2].map(|()| h.pogue(&["--android", "--download", &kye]).spawn().unwrap());
    h.wait("the game", || h.data("waydroid-pogue/running").exists());
    let window = h.window();
    assert!(window.contains("Getting ready for Android games") && window.contains("Downloading (") && window.contains("Starting Kye…"), "{window}");
    assert!(h.data("waydroid-pogue/icons").exists(), "the games' own icons are shown in file managers");
    std::thread::sleep(Duration::from_millis(500));
    run(&mut h.pogue(&["--stop", "android:com.test.Kye"]));
    for p in &mut both {
        assert!(p.wait().unwrap().success());
    }
    assert!(h.times("install") == 1 && h.times("launch") == 1, "{}", h.calls());
}

/// A waydroid-pogue from before it could do any of that: the game is added and played all the same.
#[test]
fn opened_with_an_older_runtime() {
    let h = Home::new("older", "");
    assert!(h.setup().status.success());
    h.plays(&mut h.open(&h.game_file("Kye.apk")), "com.test.Kye");
    assert!(h.times("install") == 1 && h.times("window") + h.times("about") + h.times("icons") == 0, "{}", h.calls());
    h.say("older", "");
    h.plays(&mut h.open(&h.game_file("Kye.apk")), "com.test.Kye");
}

/// A game that a waydroid-pogue plays outside Pogue goes on, whatever is asked of Pogue.
#[test]
fn games_outside_pogue_go_on() {
    let h = Home::with_a_window("outside");
    let kye = h.game_file("Kye.apk");
    run(&mut h.pogue(&["--test-android-install", &kye]));
    for f in ["in-use", "running"] {
        h.say(f, "");
    }
    let why = "started outside Pogue is running: close it first";
    for args in [&["--test-android-install", &kye][..], &["--test-android-remove", "android:com.test.Kye"]] {
        let o = h.pogue(args).output().unwrap();
        assert!(!o.status.success() && text(&o).contains(why), "{}", text(&o));
    }
    assert!(!h.pogue(&["--run", "android:com.test.Kye", "--from-gui"]).status().unwrap().success());
    assert!(std::fs::read_to_string(h.data("pogue/play/android:com.test.Kye.json")).unwrap().contains(why));
    // (the window wasn't open: Pogue's own says it, where there is a desktop)
    assert_eq!(h.open(&kye).status().unwrap().code(), Some(1));
    assert!(h.data("waydroid-pogue/running").exists() && h.games().contains("Kye") && h.times("launch") == 0, "{}", h.calls());
}

/// Pogue becomes the desktop's app for Android games' files once. What the player chooses then stays.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev opens no kinds of files")]
fn the_desktops_app_for_games_once() {
    let h = Home::with_a_window("mime");
    let types = ["vnd.android.package-archive", "x-xapk", "x-apks", "x-apkm"];
    let list = h.0.join(".config/mimeapps.list");
    let opens = |t: &str| std::fs::read_to_string(&list).unwrap().lines().find_map(|l| l.strip_prefix(&format!("application/{t}=")).map(str::to_string));
    std::fs::create_dir_all(h.0.join(".config")).unwrap();
    std::fs::write(&list, "[Default Applications]\napplication/vnd.android.package-archive=other.desktop\napplication/x-xapk=pogue.desktop;\n").unwrap();
    run(&mut h.pogue(&["--install-self"]));
    assert!(types.iter().all(|t| opens(t).as_deref() == Some("pogue-android.desktop;")), "{}", std::fs::read_to_string(&list).unwrap());
    assert_eq!(opens("x-msix").as_deref(), Some("pogue.desktop;"));
    let entry = std::fs::read_to_string(h.data("applications/pogue-android.desktop")).unwrap();
    assert!(entry.contains(" --android %f\n") && entry.contains("NoDisplay=true\n") && types.iter().all(|t| entry.contains(&format!("application/{t};"))), "{entry}");

    std::fs::write(&list, "[Added Associations]\napplication/x-apks=pogue-android.desktop;other.desktop;\n[Default Applications]\n\
        application/vnd.android.package-archive=other.desktop;\napplication/x-apks=pogue-android.desktop;\n").unwrap();
    run(&mut h.pogue(&["--install-self"]));
    assert_eq!(types.map(opens), [Some("other.desktop;".into()), None, Some("pogue-android.desktop;other.desktop;".into()), None]);

    assert!(h.data("waydroid-pogue/icons").exists());
    run(&mut h.pogue(&["--uninstall-self"]));
    let left = std::fs::read_to_string(&list).unwrap();
    assert!(!left.contains("pogue-android") && left.contains("application/x-apks=other.desktop;") && left.contains("package-archive=other.desktop;"), "{left}");
    assert!(!h.data("applications/pogue-android.desktop").exists() && !h.data("waydroid-pogue/icons").exists());
    // installed again, it is asked anew
    run(&mut h.pogue(&["--install-self"]));
    assert_eq!(opens("vnd.android.package-archive").as_deref(), Some("pogue-android.desktop;"));
}

/// The desktop's list of what opens what, where it is a link, and where it can't be read.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev opens no kinds of files")]
fn the_desktops_list_is_kept() {
    let h = Home::with_a_window("defaults");
    let (list, real) = (h.0.join(".config/mimeapps.list"), h.0.join("dotfiles/mimeapps.list"));
    for d in [&list, &real] {
        std::fs::create_dir_all(d.parent().unwrap()).unwrap();
    }
    let marker = h.data("pogue/opens-android-games");
    // (one that isn't text)
    let bytes = b"[Default Applications]\nx/y=\xff.desktop;\n";
    std::fs::write(&list, bytes).unwrap();
    run(&mut h.pogue(&["--install-self"]));
    assert!(std::fs::read(&list).unwrap() == bytes && !marker.exists());

    std::fs::remove_file(&list).unwrap();
    std::os::unix::fs::symlink("../dotfiles/mimeapps.list", &list).unwrap();
    // (its file isn't there yet, and then is)
    for before in ["", "[Default Applications]\nx/y=mine.desktop;\n"] {
        if !before.is_empty() {
            std::fs::write(&real, before).unwrap();
            std::fs::remove_file(&marker).unwrap();
        }
        run(&mut h.pogue(&["--install-self"]));
        let now = std::fs::read_to_string(&real).unwrap();
        assert!(list.is_symlink() && marker.exists() && now.contains("x-apks=pogue-android.desktop;") && now.contains(before.trim_end()), "{now}");
    }
}
