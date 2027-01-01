//! Updates of what games run on, from made-up releases served here: by the small files that make a release from the one before
//! where there are any, and as they always were where there are none. Each test in a home of its own.
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod common;
use common::ours;
use common::releases::{inside, noise, sum, Releases};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn script(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
    all.sort();
    all
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-updates-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        std::fs::set_permissions(h.0.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        h
    }

    fn data(&self, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/{p}")))
    }

    fn pogue(&self, r: &Releases, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("POGUE_TEST_GITHUB", &r.base).env("POGUE_TEST_PSP_LIST", self.0.join("psp.list"))
            .env("WINE_POGUE_DOWNLOADS_URL", format!("{}/none", r.base)).stdin(Stdio::null());
        c
    }

    fn says(&self, c: &mut Command) -> String {
        let o = c.output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success(), "{c:?}: {text}");
        text
    }

    /// A tar of a made-up program and a lot beside it, most of that the same in each version.
    fn tar(&self, top: &str, version: &str, programs: &[(&str, &str)]) -> Vec<u8> {
        let t = self.0.join("tree");
        let _ = std::fs::remove_dir_all(&t);
        for (at, text) in programs {
            script(&t.join(top).join(at), &text.replace("VERSION", version));
        }
        std::fs::write(t.join(top).join("filler"), noise(top.len() as u32, 600_000)).unwrap();
        let to = self.0.join("made.tar.xz");
        // (the scripts last, so that what is before them is the same)
        assert!(Command::new("tar").args(["--sort=name", "--mtime=@0", "--owner=0", "--group=0", "-cJf"]).arg(&to).arg("-C").arg(&t).arg(top).status().unwrap().success());
        std::fs::read(to).unwrap()
    }

    /// (the name, how it is kept: version, checksum of the file and of what is in it)
    fn kept(&self, name: &str) -> [String; 3] {
        let all: serde_json::Value = serde_json::from_slice(&std::fs::read(self.data("pogue/given/kept.json")).unwrap()).unwrap();
        ["version", "sha256", "contents"].map(|k| all[name][k].as_str().unwrap_or_default().to_string())
    }

    /// Nothing of the work is left, and of the files only what the list names.
    fn is_clean(&self) {
        let given = names(&self.data("pogue/given"));
        assert!(!given.iter().any(|n| n.starts_with('.')), "{given:?}");
        let cache = self.0.join(ours(".cache/pogue"));
        let left: Vec<PathBuf> = ["", "fetched", "psp", "android"].iter().flat_map(|d| names(&cache.join(d)).into_iter().map(|n| cache.join(d).join(n)).collect::<Vec<_>>())
            .filter(|f| f.is_file() && !f.to_string_lossy().ends_with(".lock") && f.metadata().unwrap().len() > 100_000 || f.to_string_lossy().ends_with(".delta")).collect();
        assert!(left.is_empty(), "{left:?}");
    }
}

const PSP: &[(&str, &str)] = &[("ppsspp-pogue", "#!/bin/sh\n# VERSION\necho '[]'\n")];

/// A console's program over some releases, one of them without a delta, and as somebody who skipped some.
#[test]
fn a_console() {
    let (h, r) = (Home::new("console"), Releases::new());
    let file = "ppsspp-pogue-x86_64.tar.xz";
    let tars: Vec<Vec<u8>> = (1..=5).map(|i| h.tar(".", &format!("v{i}"), PSP)).collect();
    // (the third one is as all of them were: with nothing but the file)
    let at: Vec<(String, String)> = (0..5).map(|i| {
        let (tag, before) = (format!("v{}", i + 1), format!("v{i}"));
        if i == 2 { (r.put("ppsspp-pogue", &tag, file, &tars[i]), sum(&tars[i])) } else { r.publish("ppsspp-pogue", &tag, file, &tars[i], (i > 0).then(|| (before.as_str(), &tars[i - 1][..]))) }
    }).collect();
    let set_up = |i: usize| {
        std::fs::write(h.0.join("psp.list"), format!("{}runtime v{} {} 0 {}\n", inside(&tars[i]), i + 1, at[i].1, at[i].0)).unwrap();
        let said = h.says(&mut h.pogue(&r, &["--test-psp-setup"]));
        let program = std::fs::read_to_string(h.data("pogue/psp").join("ppsspp-pogue")).or_else(|_| std::fs::read_to_string(h.data("pogue/psp/runtime/ppsspp-pogue"))).unwrap();
        assert!(program.contains(&format!("# v{}\n", i + 1)), "{program}{said}");
        h.is_clean();
        assert_eq!(h.kept("psp/runtime")[..2], [format!("v{}", i + 1), at[i].1.clone()]);
        (r.got(), h.kept("psp/runtime")[2].clone())
    };
    let whole = |i: usize| (vec![format!("ppsspp-pogue v{} {file}", i + 1).replacen(&format!(" {file}"), &format!("/{file}"), 1)], String::new());
    let by = |i: &[usize], to: usize| (i.iter().map(|i| format!("ppsspp-pogue v{}/ppsspp-pogue-x86_64.from-v{}.delta", i + 1, i)).collect::<Vec<_>>(), sum(&common::releases::unxz(&tars[to])));
    let sorted = |(mut a, b): (Vec<String>, String)| { a.sort(); (a, b) };
    assert_eq!(set_up(0), whole(0));
    // the published file that is kept is damaged: all of it comes
    let first = h.data("pogue/given").join(&at[0].1);
    let good = std::fs::read(&first).unwrap();
    std::fs::write(&first, &good[..good.len() - 1]).unwrap();
    let (mut got, made) = set_up(1);
    assert_eq!((got.pop(), made), (whole(1).0.pop(), String::new()));
    // and as it was before
    std::fs::remove_dir_all(h.data("pogue")).unwrap();
    assert_eq!(set_up(0), whole(0));
    assert_eq!(set_up(1), by(&[1], 1));
    assert_eq!(set_up(2), whole(2));
    assert_eq!(sorted(set_up(4)), by(&[3, 4], 4));
    // what a delta made is damaged: all of it comes
    let given = h.data("pogue/given");
    std::fs::write(given.join(format!("{}.zst", h.kept("psp/runtime")[2])), "x").unwrap();
    std::fs::remove_dir_all(h.data("pogue/psp")).unwrap();
    assert_eq!(set_up(4), whole(4));
}

/// A list that doesn't say what is in the files, a server that takes every question and answers none, and one that stops in the middle of a delta: all
/// of it comes, and soon.
#[test]
fn nobody_vouches_or_answers() {
    let (h, r) = (Home::new("silent"), Releases::new());
    let file = "ppsspp-pogue-x86_64.tar.xz";
    let mut last: Option<Vec<u8>> = None;
    for i in 1..=5 {
        let (tag, before) = (format!("v{i}"), format!("v{}", i - 1));
        let tar = h.tar(".", &tag, PSP);
        let (at, s) = r.publish("ppsspp-pogue", &tag, file, &tar, last.as_ref().map(|b| (before.as_str(), &b[..])));
        let says = if i == 2 { String::new() } else { inside(&tar) };
        std::fs::write(h.0.join("psp.list"), format!("{says}runtime {tag} {s} 0 {at}\n")).unwrap();
        r.silent.store(i == 3, std::sync::atomic::Ordering::Relaxed);
        r.stuck.store(i == 5, std::sync::atomic::Ordering::Relaxed);
        let begun = std::time::Instant::now();
        h.says(&mut h.pogue(&r, &["--test-psp-setup"]));
        let took = begun.elapsed().as_secs();
        assert!(if i == 3 || i == 5 { (10..40).contains(&took) } else { took < 10 }, "{i}: {took} s");
        let (small, all) = (format!("ppsspp-pogue {tag}/ppsspp-pogue-x86_64.from-{before}.delta"), format!("ppsspp-pogue {tag}/{file}"));
        assert_eq!(r.got(), match i { 4 => vec![small], 5 => vec![small, all], _ => vec![all] });
        h.is_clean();
        last = Some(tar);
    }
}

/// wine-pogue, and with it the DOSBox-X that is here.
#[test]
fn wine_pogue_and_dosbox() {
    let (h, r) = (Home::new("wine"), Releases::new());
    let file = "wine-pogue-x86_64.tar.xz";
    let tags = ["12.0-pogue1", "12.0-pogue2", "12.1-rc1-pogue3"];
    let programs = [("bin/wine", "#!/bin/sh\necho wine-VERSION\n"), ("bin/wineserver", "#!/bin/sh\n"), ("bin/wineboot", "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows\"; : > \"$WINEPREFIX/system.reg\"\n"), ("share/wine/uwp/uwptool.py", "import sys\n")];
    let tars: Vec<Vec<u8>> = tags.iter().map(|t| h.tar("wine-pogue", t, &programs)).collect();
    let install = |i: usize| {
        let (_, s) = r.publish("wine-pogue", tags[i], file, &tars[i], (i > 0).then(|| (tags[i - 1], &tars[i - 1][..])));
        r.put("wine-pogue", tags[i], &format!("{file}.sha256"), format!("{s}  {file}\n").as_bytes());
        let said = h.says(&mut h.pogue(&r, &["--test-install-runner", &format!("{}/geoffwoollams/wine-pogue/releases/download/{}", r.base, tags[i]), tags[i]]));
        assert_eq!(said.contains(&format!("Packing wine-{}", tags[i])), i > 0, "{said}");
        assert_eq!(h.says(&mut Command::new(h.data("pogue/runners/wine-pogue/bin/wine"))), format!("wine-{}\n", tags[i]));
        h.is_clean();
        assert_eq!(h.kept("wine-pogue")[..2], [tags[i].to_string(), s]);
        r.got().into_iter().filter(|f| !f.ends_with(".sha256")).collect::<Vec<_>>()
    };
    assert_eq!(install(0), [format!("wine-pogue 12.0-pogue1/{file}")]);
    assert_eq!(install(1), ["wine-pogue 12.0-pogue2/wine-pogue-x86_64.from-12.0-pogue1.delta"]);
    assert_eq!(install(2), ["wine-pogue 12.1-rc1-pogue3/wine-pogue-x86_64.from-12.0-pogue2.delta"]);
    assert!(!h.kept("wine-pogue")[2].is_empty());

    // DOSBox-X as wine-pogue downloaded it; the newer one is made from that, and the next one from what was made
    let file = "wine-pogue-dosbox-x-x86_64.tar.xz";
    let tars: Vec<Vec<u8>> = (1..=3).map(|i| h.tar("dosbox-x", &format!("2026.0{i}"), &[("bin/dosbox-x", "#!/bin/sh\necho VERSION\n")])).collect();
    let here = h.data("wine-pogue/dosbox-x");
    script(&here.join("bin/dosbox-x"), "#!/bin/sh\necho 2026.01\n");
    std::fs::write(here.join(".release"), "2026.01").unwrap();
    let came = h.0.join(ours(".cache/wine/win16"));
    std::fs::create_dir_all(&came).unwrap();
    std::fs::write(came.join("wine-pogue-2026.01.tar.xz"), &tars[0]).unwrap();
    for i in [1, 2] {
        let (tag, before) = (format!("2026.0{}", i + 1), format!("2026.0{i}"));
        let (at, s) = r.publish("dosbox-x-pogue", &tag, file, &tars[i], Some((&before, &tars[i - 1])));
        let list = r.put("dosbox-x-pogue", "list", "downloads.txt", format!("dosbox-x {tag} {s} 3 {at}\ndosbox-x 2026.09 {} 4 {at}x\n{}", "a".repeat(64), inside(&tars[i])).as_bytes());
        // (and one for a wine-pogue after this one. The list that is here is looked at for a day)
        let _ = std::fs::remove_file(h.0.join(ours(".cache/wine-pogue/downloads.txt")));
        let o = h.pogue(&r, &["--fetch-frameworks"]).env("WINE_POGUE_DOWNLOADS_URL", list).output().unwrap();
        let got: Vec<String> = r.got().into_iter().filter(|f| !f.ends_with("downloads.txt")).collect();
        assert_eq!(got, [format!("dosbox-x-pogue {tag}/wine-pogue-dosbox-x-x86_64.from-{before}.delta")], "{}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(h.says(&mut Command::new(here.join("bin/dosbox-x"))), format!("{tag}\n"));
        assert_eq!((std::fs::read_to_string(here.join(".release")).unwrap(), h.kept("dosbox-x")[0].clone()), (tag.clone(), tag));
        h.is_clean();
    }
}

/// Killed at any moment, by the power or whoever: what is there works, and the next time it is updated and nothing is left behind.
#[test]
fn killed_in_the_middle() {
    let (h, r) = (Home::new("killed"), Releases::new());
    let file = "wine-pogue-x86_64.tar.xz";
    let programs = [("bin/wine", "#!/bin/sh\necho wine-VERSION\n"), ("bin/wineserver", "#!/bin/sh\n"), ("bin/wineboot", "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows\"; : > \"$WINEPREFIX/system.reg\"\n"), ("share/wine/uwp/uwptool.py", "import sys\n")];
    let tag = |i: usize| format!("12.0-pogue{i}");
    let install = |i: usize| h.pogue(&r, &["--test-install-runner", &format!("{}/geoffwoollams/wine-pogue/releases/download/{}", r.base, tag(i)), &tag(i)]);
    let publish = |i: usize, tar: &[u8], before: Option<&[u8]>| {
        let from = tag(i - 1);
        let (_, s) = r.publish("wine-pogue", &tag(i), file, tar, before.map(|b| (from.as_str(), b)));
        r.put("wine-pogue", &tag(i), &format!("{file}.sha256"), format!("{s}  {file}\n").as_bytes());
    };
    let version = || h.says(&mut Command::new(h.data("pogue/runners/wine-pogue/bin/wine")));
    let mut old = h.tar("wine-pogue", &tag(1), &programs);
    publish(1, &old, None);
    h.says(&mut install(1));
    let mut took = std::time::Duration::from_secs(1);
    let mut before = 0;
    let mut last = tag(1);
    for i in 2..=13 {
        let new = h.tar("wine-pogue", &tag(i), &programs);
        publish(i, &new, Some(&old));
        old = new;
        let mut in_place = false;
        // (the first one tells how long it takes)
        if i > 2 {
            let mut c = install(i).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            std::thread::sleep(took * (i as u32 - 2) / 12);
            before += c.try_wait().unwrap().is_none() as usize;
            let _ = c.kill();
            c.wait().unwrap();
            let is = version();
            assert!(is == format!("wine-{}\n", tag(i)) || is == format!("wine-{}\n", tag(i - 1)), "{is}");
            in_place = is == format!("wine-{}\n", tag(i));
        }
        r.got();
        let begun = std::time::Instant::now();
        h.says(&mut install(i));
        took = if i == 2 { begun.elapsed() } else { took };
        assert_eq!(version(), format!("wine-{}\n", tag(i)));
        assert!(r.got().iter().all(|f| !f.ends_with(file)), "all of it came, at {i}");
        h.is_clean();
        // (ended when it was in place, an older one may still be what is kept: the next time it goes on from that)
        let kept = h.kept("wine-pogue")[0].clone();
        assert!(kept == tag(i) || in_place && kept == last, "{kept}, at {i}");
        last = kept;
        assert_eq!(names(&h.data("pogue/runners")), ["wine-pogue"], "at {i}");
    }
    assert!(before > 0, "it was over before it was killed");
}

/// With a signed list, a release and a list of downloads are what that says: the checksum files beside a release aren't asked, a
/// release it doesn't name yet is none, and one it names with another checksum isn't installed.
#[test]
fn by_the_signed_list() {
    let (h, r) = (Home::new("signed"), Releases::new());
    let dir = h.0.join("sign");
    std::fs::create_dir_all(&dir).unwrap();
    let run = |c: &mut Command| h.says(c.current_dir(&dir)).trim().to_string();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/sign-list.py");
    run(Command::new("openssl").args(["genpkey", "-algorithm", "ed25519", "-out", "key.pem"]));
    let key = run(Command::new(script).args(["--public", "key.pem"]));
    std::fs::write(dir.join("pogue"), "a Pogue").unwrap();
    std::fs::write(dir.join("none"), "").unwrap();
    let list = r.put("pogue-data", "main", "signed.txt", b"");
    // the next list, with these beside what the one before it had: its text
    let sign = |more: &[&str]| {
        let before: &[&str] = if dir.join("signed.txt").exists() { &["--before", "signed.txt"] } else { &[] };
        run(Command::new(script).args(["key.pem", "signed.txt", "--file", "pogue", env!("CARGO_PKG_VERSION"), "x86_64", "pogue"]).args(before).args(more));
        let text = std::fs::read(dir.join("signed.txt")).unwrap();
        r.put("pogue-data", "main", "signed.txt", &text);
        text
    };
    let pogue = |args: &[&str]| {
        let mut c = h.pogue(&r, args);
        // (its lists are the signed one's; their files are at no https address)
        c.env_remove("POGUE_TEST_PSP_LIST").env("POGUE_TEST_PATCHES_LIST", dir.join("none")).env("POGUE_TEST_SIGNED_LIST", &list).env("POGUE_TEST_SIGN_KEY", &key);
        c
    };
    let fails = |c: &mut Command| {
        let o = c.output().unwrap();
        assert!(!o.status.success(), "{c:?}");
        String::from_utf8_lossy(&o.stderr).to_string()
    };

    let file = "wine-pogue-x86_64.tar.xz";
    let tags = ["12.0-pogue1", "12.0-pogue2", "12.0-pogue3"];
    let programs = [("bin/wine", "#!/bin/sh\necho wine-VERSION\n"), ("bin/wineserver", "#!/bin/sh\n"), ("bin/wineboot", "#!/bin/sh\nmkdir -p \"$WINEPREFIX/drive_c/windows\"; : > \"$WINEPREFIX/system.reg\"\n"), ("share/wine/uwp/uwptool.py", "import sys\n")];
    let tars: Vec<Vec<u8>> = tags.iter().map(|t| h.tar("wine-pogue", t, &programs)).collect();
    // (a release has no checksum file: nobody asks for it)
    let publish = |i: usize| drop(r.publish("wine-pogue", tags[i], file, &tars[i], (i > 0).then(|| (tags[i - 1], &tars[i - 1][..]))));
    let named = |i: usize, tar: &[u8]| {
        std::fs::write(dir.join(file), tar).unwrap();
        sign(&["--file", "wine-pogue", tags[i], "x86_64", file])
    };
    let install = |i: usize| pogue(&["--test-install-runner", &format!("{}/geoffwoollams/wine-pogue/releases/download/{}", r.base, tags[i]), tags[i]]);
    let wine = || h.says(&mut Command::new(h.data("pogue/runners/wine-pogue/bin/wine")));
    let got = || r.got().into_iter().filter(|f| !f.ends_with("signed.txt")).collect::<Vec<_>>();

    // a list that isn't in it is none
    publish(0);
    let first = named(0, &tars[0]);
    let said = fails(&mut pogue(&["--test-psp-setup"]));
    assert!(said.contains("downloads_psp.txt: the signed list has no such list") && got().is_empty(), "{said}");
    h.says(&mut install(0));
    assert_eq!((wine(), got()), ("wine-12.0-pogue1\n".to_string(), vec![format!("wine-pogue 12.0-pogue1/{file}")]));

    // published, and not in the list yet: nothing of it is asked for
    publish(1);
    let said = fails(&mut install(1));
    assert!(said.contains("wine-pogue 12.0-pogue2: the signed list doesn't name it") && got().is_empty(), "{said}");
    // named as another file: what comes isn't put in place
    named(1, &tars[2]);
    fails(&mut install(1));
    assert_eq!(wine(), "wine-12.0-pogue1\n");
    assert!(!h.data("pogue/given").join(sum(&tars[1])).exists());
    // named as it is, with what is in it: the delta makes that
    r.got();
    named(1, &tars[1]);
    h.says(&mut install(1));
    assert_eq!((wine(), got()), ("wine-12.0-pogue2\n".to_string(), vec!["wine-pogue 12.0-pogue2/wine-pogue-x86_64.from-12.0-pogue1.delta".to_string()]));
    assert_eq!(h.kept("wine-pogue"), [tags[1].to_string(), sum(&tars[1]), sum(&common::releases::unxz(&tars[1]))]);
    h.is_clean();

    // a list of downloads is the one in it
    let tar = h.tar(".", "v1", PSP);
    let (at, s) = r.publish("ppsspp-pogue", "v1", "ppsspp-pogue-x86_64.tar.xz", &tar, None);
    std::fs::write(dir.join("downloads_psp.txt"), format!("{}runtime v1 {s} 0 {at}\n", inside(&tar))).unwrap();
    publish(2);
    named(2, &tars[2]);
    let newest = sign(&["--list", "downloads_psp.txt"]);
    h.says(&mut pogue(&["--test-psp-setup"]));
    assert!(std::fs::read_to_string(h.data("pogue/psp").join("ppsspp-pogue")).or_else(|_| std::fs::read_to_string(h.data("pogue/psp/runtime/ppsspp-pogue"))).unwrap().contains("# v1\n"));
    assert_eq!(std::fs::read(h.data("pogue/signed.txt")).unwrap(), newest);

    // an older list is online again: the one that is here counts, which names the third release
    r.put("pogue-data", "main", "signed.txt", &first);
    r.got();
    h.says(&mut install(2));
    assert_eq!((wine(), got()), ("wine-12.0-pogue3\n".to_string(), vec!["wine-pogue 12.0-pogue3/wine-pogue-x86_64.from-12.0-pogue2.delta".to_string()]));
    assert_eq!(std::fs::read(h.data("pogue/signed.txt")).unwrap(), newest);
    h.is_clean();
}
