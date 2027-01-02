//! Downloadable content and updates for games of the original Xbox, the PSP and the Wii, through Pogue's own commands: each
//! test in a home of its own, with a small script in place of the three runners.
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::ours;

/// A game is a file with "GAME", its id and its name, content one with "CONTENT" (or "UPDATE"), the id and a name: an
/// update that says "old" isn't newer than the game, and one that
/// says "japan" is for another edition. As the real ones do, `info` says so as an error when there is no game.
const FAKE: &str = r#"#!/usr/bin/env python3
import json, os, signal, sys, time
data = next(v for k, v in os.environ.items() if k.endswith("_POGUE_DATA")); os.makedirs(data, exist_ok=True)
with open(data + "/calls", "a") as calls: print(json.dumps(sys.argv[1:]), file=calls)
def files(at):
    if os.path.isfile(at): return [at]
    return sorted(os.path.join(d, n) for d, _, all in os.walk(at) for n in all)
def said(f):
    with open(f, "rb") as file: at = file.read()
    if b"@@" not in at: return None
    s = at[at.index(b"@@") + 2:].decode().split("|")
    # (another console's isn't known here)
    return s if {8: "XBOX", 9: "PPSSPP"}.get(len(s[1]), "DOLPHIN") in " ".join(k for k in os.environ if k.endswith("_POGUE_DATA")) else None
what, rest = sys.argv[1], sys.argv[2:]
if what == "info":
    games = [(f, said(f)) for f in files(rest[0])]
    games = [{"path": f, "name": s[2], "title_id": s[1], "system": "wii" if len(s[1]) == 6 else "psp"} for f, s in games if s and s[0] == "GAME"]
    if not games:
        print(json.dumps({"error": {"code": "not-a-game", "message": "no game"}})); sys.exit(1)
    print(json.dumps(games))
elif what == "content":
    found = []
    for f in files(rest[1]):
        s = said(f)
        if not s or s[0] == "GAME": continue
        folder = os.path.basename(f).lower() in ("contentmeta.xbx", "default.xbe", "pboot.pbp")
        at = os.path.dirname(f) if folder else f
        one = {"kind": "update" if s[0] == "UPDATE" else "dlc", "title_id": s[1], "name": s[2], "game": "Its Game", "path": at, "file": os.path.basename(at),
               "size": sum(map(os.path.getsize, files(at))), "whole": s[3:] != ["cut"], "fits": "unknown", "why": ""}
        if "--game" in rest: one["fits"], one["why"] = {"old": ("no", "not-newer"), "japan": ("no", "another-edition")}.get(s[-1], ("yes", ""))
        if len(s[1]) == 4: one["games"] = [s[1].upper()] if s[1] != "sZAE" else ["SZAE", "SZBE"]
        found.append(one)
    print(json.dumps(found))
elif what == "launch":
    def end(*_): os.remove(data + "/running"); sys.exit(0)
    signal.signal(signal.SIGTERM, end)
    open(data + "/running", "w").close()
    while True: time.sleep(0.05)
else: print("[]")
"#;

/// The consoles' keys and programs, each with a game's id, and content's.
const ALL: [(&str, &str, &str, &str); 3] = [("xbox", "xbox-pogue", "54530010", "54530010"), ("psp", "ppsspp-pogue", "TEST00001", "TEST00001"), ("gamecube", "dolphin-pogue", "WTSE01", "wTSE")];

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn run(cmd: &mut Command) -> String {
    let o = cmd.output().unwrap();
    assert!(o.status.success(), "{cmd:?}: {}", text(&o));
    text(&o)
}

/// What the script reads, after the start that a real file of the kind has.
fn of(start: &[u8], says: &str) -> Vec<u8> {
    [start, b"@@", says.as_bytes()].concat()
}

/// A disc image of the console's.
fn disc(key: &str, says: &str) -> Vec<u8> {
    let mut d = vec![0u8; 34 * 2048];
    match key {
        "xbox" => {
            d[0x10000..0x10014].copy_from_slice(b"MICROSOFT*XBOX*MEDIA");
            d[0x10014..0x1001C].copy_from_slice(&[33u32, 2048].map(u32::to_le_bytes).concat());
            let file = [&[0u32, 40, 100].map(u32::to_le_bytes).concat()[..], &[0x80, 11], b"default.xbe"].concat();
            d[33 * 2048..33 * 2048 + file.len()].copy_from_slice(&file);
        }
        "psp" => {
            d[0x8000..0x8007].copy_from_slice(b"\x01CD001\x01");
            d[0x809E..0x80A2].copy_from_slice(&20u32.to_le_bytes());
            d[0x80A6..0x80AA].copy_from_slice(&2048u32.to_le_bytes());
            // (its first folder has the one that all its discs have)
            let mut one = [0u8; 42];
            (one[0], one[2], one[32]) = (42, 21, 8);
            one[33..41].copy_from_slice(b"PSP_GAME");
            d[0xA000..0xA02A].copy_from_slice(&one);
        }
        _ => d[0x18..0x1C].copy_from_slice(&0x5D1C9EA3u32.to_be_bytes()),
    }
    of(&d, says)
}

fn xbox_content(says: &str) -> Vec<u8> {
    let mut d = vec![0u8; 0x40];
    d[0x14..0x18].copy_from_slice(b"XCSF");
    of(&d, says)
}

fn wii_content(says: &str) -> Vec<u8> {
    let mut d = vec![0u8; 0x400];
    d[..8].copy_from_slice(&[0, 0, 0, 0x20, b'I', b's', 0, 0]);
    // (the title's number is in the third part, after a ticket)
    d[16..20].copy_from_slice(&0x2A4u32.to_be_bytes());
    let at = 64 + 0x2C0 + 0x18C;
    d.resize(0x600, 0);
    d[at..at + 4].copy_from_slice(&0x10005u32.to_be_bytes());
    of(&d, says)
}

fn psp_package(says: &str) -> Vec<u8> {
    let mut d = vec![0u8; 0x100];
    d[..8].copy_from_slice(b"\x7fPKG\x80\0\0\x02");
    d[8..16].copy_from_slice(&[0xC0u32, 1].map(u32::to_be_bytes).concat());
    d[0xC0..0xCC].copy_from_slice(&[2u32, 4, 7].map(u32::to_be_bytes).concat());
    d[0xE7] = 1;
    of(&d, says)
}

impl Home {
    fn new(name: &str) -> Home {
        let h = Home(std::env::temp_dir().join(format!("pogue-content-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&h.0);
        std::fs::create_dir_all(h.0.join("run")).unwrap();
        for (key, program, ..) in ALL {
            let p = h.put(&format!(".local/share/pogue/{key}/runtime/{program}"), FAKE.as_bytes());
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            h.put(&format!(".local/share/pogue/{key}/installed.json"), br#"{"ready":true}"#);
        }
        h
    }

    fn put(&self, p: &str, what: &[u8]) -> PathBuf {
        let p = self.0.join(ours(p));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, what).unwrap();
        p
    }

    fn pogue(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_pogue"));
        c.args(args).env_clear().env("POGUE_TEST_ALONE", "1").env("PATH", std::env::var("PATH").unwrap()).env("HOME", &self.0).env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("USER", "kim").env("LANG", "C").env("POGUE_NO_FOCUS", "1").env("WINE_UWP_DIR", self.0.join("wine")).stdin(Stdio::null());
        c
    }

    fn of(&self, key: &str, p: &str) -> PathBuf {
        self.0.join(ours(&format!(".local/share/pogue/{key}/{p}")))
    }

    fn add(&self, key: &str, p: &Path) -> String {
        run(&mut self.pogue(&[&format!("--test-{key}-add"), p.to_str().unwrap()]))
    }

    fn read(&self, p: PathBuf) -> Value {
        std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// The library's games: "console:id".
    fn games(&self) -> Vec<String> {
        let mut all: Vec<String> = ALL.iter().flat_map(|(key, ..)| self.read(self.of(key, "games.json")).as_object().cloned().unwrap_or_default().into_iter().map(move |(id, _)| format!("{key}:{id}"))).collect();
        all.sort();
        all
    }

    /// Start a game and stop it: the content it was given.
    fn given(&self, key: &str, id: &str) -> Vec<PathBuf> {
        let _ = std::fs::remove_file(self.of(key, "data/calls"));
        let game = format!("{key}:{}", id.to_lowercase());
        let mut p = self.pogue(&["--run", &game, "--from-gui"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !self.of(key, "data/running").exists() {
            assert!(Instant::now() < until && p.try_wait().unwrap().is_none(), "{game} doesn't start: {}", self.read(self.0.join(ours(&format!(".local/share/pogue/play/{game}.json")))));
            std::thread::sleep(Duration::from_millis(20));
        }
        run(&mut self.pogue(&["--stop", &game]));
        p.wait().unwrap();
        let calls = std::fs::read_to_string(self.of(key, "data/calls")).unwrap();
        let launch: Vec<String> = calls.lines().map(|l| serde_json::from_str::<Vec<String>>(l).unwrap()).rfind(|c| c[0] == "launch").unwrap();
        let mut all: Vec<PathBuf> = launch.windows(2).filter(|w| w[0] == "--content").map(|w| (&w[1]).into()).collect();
        all.sort();
        all
    }

    fn notes(&self, key: &str, id: &str) -> String {
        run(&mut self.pogue(&[&format!("--test-{key}-notes"), &id.to_lowercase()]))
    }

    /// Games of all three with content and updates, under one folder. What each game is to be given.
    fn mixed(&self, at: &str) -> [Vec<PathBuf>; 3] {
        let put = |p: &str, what: &[u8]| self.put(&format!("{at}/{p}"), what);
        let up = |p: PathBuf| p.parent().unwrap().to_path_buf();
        for (key, _, id, _) in ALL {
            put(&format!("games/{key}.iso"), &disc(key, &format!("GAME|{id}|Kites of {key}")));
        }
        let xbox = vec![up(put("dlc/TDATA/54530010/$c/5453001000000001/ContentMeta.xbx", &xbox_content("CONTENT|54530010|Streets"))),
                        up(put("dlc/TDATA/54530010/$u/default.xbe", &of(b"XBEH", "UPDATE|54530010|")))];
        put("dlc/older/$u/default.xbe", &of(b"XBEH", "UPDATE|54530010|Version 1|old"));
        put("dlc/japan/$u/default.xbe", &of(b"XBEH", "UPDATE|54530010|Version 5|japan"));
        let mut psp = vec![put("dlc/words.pkg", &psp_package("CONTENT|TEST00001|Words")), up(put("dlc/TEST00001/PBOOT.PBP", &of(b"\0PBP", "UPDATE|TEST00001|1.03")))];
        psp.sort();
        let wii = vec![put("dlc/songs.wad", &wii_content("CONTENT|wTSE|Songs"))];
        put("dlc/else.wad", &wii_content("CONTENT|wTXE|Other songs"));
        [xbox, psp, wii]
    }
}

/// Every file under a folder, with what is in it.
fn files(at: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
        if e.path().is_dir() { all.extend(files(&e.path())) } else { all.push((e.path(), std::fs::read(e.path()).unwrap())) }
    }
    all.sort();
    all
}

#[test]
fn a_mixed_folder_adds_everything_and_each_game_starts_with_its_own() {
    let h = Home::new("mixed");
    let want = h.mixed("mix");
    let mix = h.0.join("mix");
    let before = files(&mix);
    let seen = run(&mut h.pogue(&["--test-consoles", mix.to_str().unwrap()]));
    assert!(["Xbox", "Psp", "Nintendo"].iter().all(|c| seen.contains(c)), "{seen}");
    let said = ALL.map(|(key, ..)| h.add(key, &mix));
    for (n, line) in [(0, "Streets is added to Kites of xbox"), (0, "Update (Its Game) is added to Kites of xbox"), (0, "Version 1 is no newer than Kites of xbox: the game starts without it"),
                      (0, "Version 5 was made for another edition of Kites of xbox: the game starts without it"),
                      (1, "Words is added to Kites of psp"), (1, "1.03 is added to Kites of psp"), (2, "Songs is added to Kites of gamecube"),
                      (2, "Other songs is added, but its game isn't in your library yet: Its Game")] {
        assert!(said[n].contains(line), "{line}: {}", said[n]);
    }
    assert_eq!(h.games(), ["gamecube:wtse01", "psp:test00001", "xbox:54530010"]);
    for ((key, _, id, _), want) in ALL.iter().zip(&want) {
        assert_eq!(&h.given(key, id), want);
        // nothing was copied
        assert!(files(&h.of(key, "data")).iter().all(|f| f.0.ends_with("calls")));
    }
    let notes = h.notes("xbox", "54530010");
    assert!(notes.contains("No newer than the game, and not used: Version 1") && notes.contains("Made for another edition of the game, and not used: Version 5"), "{notes}");
    assert_eq!(files(&mix), before);
    // away: the game starts all the same, and with them again once they are back
    std::fs::rename(mix.join("dlc"), h.0.join("away")).unwrap();
    ALL.iter().for_each(|(key, _, id, _)| assert_eq!(h.given(key, id), [] as [PathBuf; 0]));
    std::fs::rename(h.0.join("away"), mix.join("dlc")).unwrap();
    ALL.iter().zip(&want).for_each(|((key, _, id, _), want)| assert_eq!(&h.given(key, id), want));
    // a game that is removed leaves them
    for (key, _, id, _) in ALL {
        run(&mut h.pogue(&[&format!("--test-{key}-remove"), &id.to_lowercase()]));
    }
    assert_eq!((files(&mix), h.games().len()), (before, 0));
}

#[test]
fn one_file_that_is_dropped() {
    let h = Home::new("one");
    let want = h.mixed("mix");
    let dlc = h.0.join("mix/dlc");
    let see = |p: &str| run(&mut h.pogue(&["--test-consoles", dlc.join(p).to_str().unwrap()]));
    for (p, key, says, console) in [("TDATA/54530010/$c/5453001000000001/ContentMeta.xbx", "xbox", "Streets", "Xbox"), ("TDATA/54530010/$u/default.xbe", "xbox", "Update (Its Game)", "Xbox"),
                                    ("words.pkg", "psp", "Words", "Psp"), ("TEST00001/PBOOT.PBP", "psp", "1.03", "Psp"), ("songs.wad", "gamecube", "Songs", "Nintendo")] {
        assert!(see(p).contains(&format!("Games([{console}])")), "{}", see(p));
        let said = h.add(key, &dlc.join(p));
        assert!(said.contains(&format!("{says} is added, but its game isn't in your library yet: Its Game")), "{said}");
    }
    assert!(h.games().is_empty());
    // the games come later
    for ((key, _, id, _), want) in ALL.iter().zip(&want) {
        h.add(key, &h.0.join(format!("mix/games/{key}.iso")));
        assert_eq!(&h.given(key, id), want);
    }
    // damaged
    let cut = h.put("cut.wad", &wii_content("CONTENT|wTSE|Cut|cut"));
    let o = h.pogue(&["--test-gamecube-add", cut.to_str().unwrap()]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("cut.wad: its files are damaged or incomplete"), "{}", text(&o));
    // a package for another console isn't the PSP's
    let mut other = psp_package("CONTENT|TEST00001|Other");
    other[7] = 1;
    let other = h.put("other.pkg", &other);
    assert!(!run(&mut h.pogue(&["--test-consoles", other.to_str().unwrap()])).contains("Psp"));
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, what) in files {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(what).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// Archives with content, with a game or without: each goes into the folder of its kind, and the game starts with it.
#[test]
fn archives_with_content() {
    let h = Home::new("archives");
    let take = |all: &[(&str, &[(&str, &[u8])])]| {
        let all: Vec<String> = all.iter().map(|(n, files)| h.put(&format!("in/{n}"), &zip_of(files)).display().to_string()).collect();
        run(h.pogue(&["--test-archives"]).args(&all))
    };
    let games = h.0.join(ours("Games/Pogue"));
    let there = || files(&games).into_iter().map(|f| f.0.strip_prefix(&games).unwrap().display().to_string()).filter(|f| !f.contains(".pogue-")).collect::<Vec<_>>();
    // the game has the archive's content and update with it
    let (xbe, meta) = (of(b"XBEH", "UPDATE|54530010|"), xbox_content("CONTENT|54530010|Streets"));
    let xbox: &[(&str, &[u8])] = &[("Kites/kites.iso", &disc("xbox", "GAME|54530010|Kites")), ("Kites/TDATA/54530010/$c/5453001000000001/ContentMeta.xbx", &meta),
                                   ("Kites/TDATA/54530010/$c/5453001000000001/a.dat", b"1"), ("Kites/TDATA/54530010/$u/default.xbe", &xbe)];
    let said = take(&[("Kites.zip", xbox)]);
    assert!(said.contains("Streets is added to Kites") && said.contains("isn't needed any more"), "{said}");
    // (into the game's own folder, as it has one)
    let of_xbox = ["Xbox/Kites/DLC/Kites/TDATA/54530010/$c/5453001000000001/ContentMeta.xbx", "Xbox/Kites/DLC/Kites/TDATA/54530010/$c/5453001000000001/a.dat",
                   "Xbox/Kites/Updates/Kites/TDATA/54530010/$u/default.xbe", "Xbox/Kites/kites.iso"];
    assert_eq!(there(), of_xbox);
    assert_eq!(h.given("xbox", "54530010"), [games.join("Xbox/Kites/DLC/Kites/TDATA/54530010/$c/5453001000000001"), games.join("Xbox/Kites/Updates/Kites/TDATA/54530010/$u")]);
    take(&[("Kites.zip", xbox)]);
    assert_eq!(there(), of_xbox);
    // two that have no folder of their own don't end up in one another
    let loose = |says: &str| xbox_content(&format!("CONTENT|54530010|{says}"));
    take(&[("One.zip", &[("ContentMeta.xbx", &loose("One")), ("b.dat", b"1")]), ("Two.zip", &[("ContentMeta.xbx", &loose("Two")), ("b.dat", b"2")])]);
    let own = |n: &str| games.join(format!("Xbox/Kites/DLC/{n}"));
    assert!(own("One/ContentMeta.xbx").is_file() && own("Two/b.dat").is_file() && h.given("xbox", "54530010").len() == 4, "{:?}", there());
    // content whose game isn't here: several games of one console, one of which it may be
    let (words, both, songs) = (psp_package("CONTENT|TEST00001|Words"), [("TEST00001/PBOOT.PBP", of(b"\0PBP", "UPDATE|TEST00001|1.03")), ("TEST00001/more.edat", of(b"\0PSPEDAT", "CONTENT|TEST00001|More"))], wii_content("CONTENT|sZAE|Songs"));
    let both: Vec<(&str, &[u8])> = both.iter().map(|(n, d)| (*n, &d[..])).collect();
    let said = take(&[("words.zip", &[("words.pkg", &words)]), ("both.zip", &both), ("songs.zip", &[("songs.wad", &songs)])]);
    assert!(said.contains("Not needed any more, and can be deleted or moved: words.zip, both.zip, songs.zip"), "{said}");
    let now = there();
    for f in ["PSP/DLC/Its Game/words.pkg", "PSP/Updates/Its Game/TEST00001/PBOOT.PBP", "PSP/Updates/Its Game/TEST00001/more.edat", "Wii/DLC/Its Game/songs.wad"] {
        assert!(now.iter().any(|n| n == f), "{f}: {now:?}");
    }
    // (its game comes later)
    h.add("gamecube", &h.put("band.iso", &disc("gamecube", "GAME|SZBE69|Band")));
    assert_eq!(h.given("gamecube", "SZBE69"), [games.join("Wii/DLC/Its Game/songs.wad")]);
}

/// The entry of a game that isn't here goes with its content, and the folders made for that; the archive brings all of it back.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn content_that_comes_back() {
    let h = Home::new("back");
    let zip = h.put("in/words.zip", &zip_of(&[("words.pkg", &psp_package("CONTENT|TEST00001|Words"))]));
    let (dlc, out) = (h.0.join(ours("Games/Pogue/PSP/DLC")), h.0.join(ours(".local/share/pogue/folders/extras.json")));
    let take = || run(&mut h.pogue(&["--test-archives", zip.to_str().unwrap()]));
    let is_out = || h.read(out.clone()).to_string().contains("test00001");
    for _ in 0..2 {
        take();
        assert!(dlc.join("Its Game/words.pkg").is_file() && !is_out());
        let said = run(&mut h.pogue(&["--test-remove-game", "psp:test00001", "extras", "--go"]));
        assert!(!dlc.join("Its Game").exists() && is_out(), "{said}");
    }
    // also when it was there all the time
    take();
    run(&mut h.pogue(&["--test-remove-game", "psp:test00001", "--go"]));
    assert!(is_out() && dlc.join("Its Game/words.pkg").is_file());
    take();
    assert!(!is_out());
}

/// Content that is for several games is given to each of them.
#[test]
fn for_several_games() {
    let h = Home::new("several");
    for id in ["SZAE69", "SZBE69", "SZCE69"] {
        h.add("gamecube", &h.put(&format!("{id}.iso"), &disc("gamecube", &format!("GAME|{id}|Band {id}"))));
    }
    let songs = h.put("songs.wad", &wii_content("CONTENT|sZAE|Songs"));
    h.add("gamecube", &songs);
    assert_eq!(["SZAE69", "SZBE69", "SZCE69"].map(|id| h.given("gamecube", id).len()), [1, 1, 0]);
}

/// The same game for two parts of the world: each has the content for its own.
#[test]
fn two_regions_of_one_game() {
    let h = Home::new("regions");
    for (key, one, other) in [("gamecube", ("WTSE01", "wTSE"), ("WTSP01", "wTSP")), ("psp", ("TEST00001", "TEST00001"), ("TESP00001", "TESP00001"))] {
        let own = [one, other].map(|(id, of)| {
            h.put(&format!("{key}/{id}.iso"), &disc(key, &format!("GAME|{id}|Kites")));
            let says = format!("CONTENT|{of}|Songs");
            h.put(&format!("{key}/{of}.{}", if key == "psp" { "pkg" } else { "wad" }), &if key == "psp" { psp_package(&says) } else { wii_content(&says) })
        });
        h.add(key, &h.0.join(key));
        assert_eq!([one, other].map(|(id, _)| h.given(key, id)), own.map(|p| vec![p]));
    }
}

/// They go to another computer with their game, and are used there from Pogue's own folder.
#[test]
fn content_goes_along() {
    let (h, to) = (Home::new("along-from"), Home::new("along-to"));
    let want = h.mixed("mix");
    for ((key, _, id, _), want) in ALL.iter().zip(&want) {
        h.add(key, &h.0.join("mix"));
        let bundle = h.0.join("a.pogue").display().to_string();
        run(&mut h.pogue(&["--bundle", &bundle, &format!("{key}:{}", id.to_lowercase())]));
        run(&mut to.pogue(&["--test-unbundle", &bundle]));
        std::fs::remove_file(&bundle).unwrap();
        let there = to.given(key, id);
        assert!(there.iter().all(|p| p.starts_with(to.of(key, "data/dlc"))), "{there:?}");
        let what = |all: &[PathBuf]| {
            let mut all: Vec<Vec<u8>> = all.iter().flat_map(|p| if p.is_dir() { files(p).into_iter().map(|f| f.1).collect() } else { vec![std::fs::read(p).unwrap()] }).collect();
            all.sort();
            all
        };
        assert_eq!(what(&there), what(want));
        // there they are the game's, and go with it
        run(&mut to.pogue(&[&format!("--test-{key}-remove"), &id.to_lowercase()]));
        assert!(files(&to.of(key, "data/dlc")).is_empty(), "{:?}", files(&to.of(key, "data/dlc")));
    }
}

/// Found by themselves in the folder of games. What an earlier Pogue took for a game there isn't one any more.
#[test]
fn found_in_the_folder_of_games() {
    let h = Home::new("found");
    let want = h.mixed("Games/Pogue/mix");
    let songs = &want[2][0];
    h.put(".local/share/pogue/gamecube/games.json", json!({"wtse": {"path": songs, "name": "Songs", "title_id": "wTSE"}}).to_string().as_bytes());
    let mut open = h.pogue(&["--test-folders"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let count = |key: &str| h.read(h.of(key, "extras.json")).as_array().map_or(0, |a| a.len());
    let until = Instant::now() + Duration::from_secs(40);
    // (and asked whether the games take their updates)
    let asked = || ["xbox", "psp"].iter().all(|key| h.read(h.of(key, "extras.json")).as_array().is_some_and(|a| a.iter().all(|e| e["kind"] == "dlc" || !e["answers"].is_null())));
    while h.games() != ["gamecube:wtse01", "psp:test00001", "xbox:54530010"] || (count("xbox"), count("psp"), count("gamecube")) != (4, 2, 2) || !asked() {
        assert!(Instant::now() < until, "{:?} {:?}", h.games(), ALL.map(|(key, ..)| h.read(h.of(key, "extras.json"))));
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(open.stdin.take());
    open.wait().unwrap();
    for ((key, _, id, _), want) in ALL.iter().zip(&want) {
        assert_eq!(&h.given(key, id), want);
    }
}

/// A runner from before there was this: its games start as they did.
#[test]
fn an_older_runner() {
    let h = Home::new("older");
    let want = h.mixed("mix");
    let old = h.of("gamecube", "runtime/dolphin-pogue");
    std::fs::write(&old, FAKE.replace("elif what == \"content\":", "elif what == \"content\": sys.exit(2)\nelif what == \"none\":").replace("s and s[0] == \"GAME\"", "s")).unwrap();
    h.add("gamecube", &h.0.join("mix/games/gamecube.iso"));
    assert!(h.given("gamecube", "WTSE01").is_empty());
    let o = h.pogue(&["--test-gamecube-add", want[2][0].to_str().unwrap()]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("has to be updated first"), "{}", text(&o));
    // (which took it for a game itself)
    assert_eq!(h.games(), ["gamecube:wtse01"]);
    // received with its game: said too, and there once the same comes again with a newer runner
    let from = Home::new("older-from");
    from.mixed("mix");
    from.add("gamecube", &from.0.join("mix"));
    let bundle = from.0.join("a.pogue").display().to_string();
    run(&mut from.pogue(&["--bundle", &bundle, "gamecube:wtse01"]));
    let o = h.pogue(&["--test-unbundle", &bundle]).output().unwrap();
    assert!(text(&o).contains("has to be updated first"), "{}", text(&o));
    std::fs::write(&old, FAKE).unwrap();
    run(&mut h.pogue(&["--test-unbundle", &bundle]));
    assert_eq!(h.given("gamecube", "WTSE01").len(), 1);
}

/// Content without its game has one entry, which the game takes the place of, and stays out once either is removed.
#[test]
fn an_entry_until_the_game_is_here() {
    let h = Home::new("entry");
    h.mixed("mix");
    let _ = std::fs::remove_file(h.0.join("mix/dlc/else.wad"));
    let listed = || {
        let mut all: Vec<String> = run(&mut h.pogue(&["--list-games", "all"])).lines().filter(|l| ALL.iter().any(|a| l.starts_with(&format!("{}:", a.0)))).map(|l| l.split('\t').take(2).collect::<Vec<_>>().join(" ")).collect();
        all.sort();
        all
    };
    let entries = ["gamecube:wtse Its Game", "psp:test00001 Its Game", "xbox:54530010 Its Game"];
    let remove = |id: &str| { run(&mut h.pogue(&["--test-remove-game", id, "--go"])); };
    let dlc = h.0.join("mix/dlc");
    let before = files(&dlc);
    ALL.iter().for_each(|(key, ..)| { h.add(key, &dlc); });
    assert_eq!(listed(), entries);
    entries.iter().for_each(|e| remove(e.split(' ').next().unwrap()));
    assert!(listed().is_empty());
    ALL.iter().for_each(|(key, ..)| { h.add(key, &dlc); });
    assert_eq!(listed(), entries);
    ALL.iter().for_each(|(key, ..)| { h.add(key, &h.0.join(format!("mix/games/{key}.iso"))); });
    let games = ["gamecube:wtse01", "psp:test00001", "xbox:54530010"];
    assert_eq!(listed().iter().map(|l| l.split(' ').next().unwrap()).collect::<Vec<_>>(), games);
    games.iter().for_each(|g| remove(g));
    assert!(listed().is_empty(), "{:?}", listed());
    assert_eq!(files(&dlc), before);
}

/// With the tick for it, a game's content goes to the Trash, folders too, and nothing else does.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn removed_with_a_tick() {
    let h = Home::new("tick");
    let want = h.mixed("mix");
    let remove = |id: &str, on: &[&str]| { run(&mut h.pogue(&[&["--test-remove-game", id, "--go"], on].concat())); };
    for ((key, _, id, _), want) in ALL.iter().zip(&want) {
        h.add(key, &h.0.join("mix"));
        remove(&format!("{key}:{}", id.to_lowercase()), &["extras"]);
        assert!(want.iter().all(|p| !p.exists()), "{want:?}");
        assert!(h.0.join(format!("mix/games/{key}.iso")).is_file());
    }
    // no empty folder is left, and another game's content is
    assert!(!h.0.join("mix/dlc/TDATA").exists() && h.0.join("mix/dlc/else.wad").is_file());
    // shared by two games: it stays while the other is here
    for id in ["SZAE69", "SZBE69"] {
        h.add("gamecube", &h.put(&format!("two/{id}.iso"), &disc("gamecube", &format!("GAME|{id}|Band {id}"))));
    }
    let songs = h.put("two/dlc/songs.wad", &wii_content("CONTENT|sZAE|Songs"));
    h.add("gamecube", &songs);
    let o = h.pogue(&["--test-remove-game", "gamecube:szae69", "--go", "extras"]).output().unwrap();
    assert!(!o.status.success() && text(&o).contains("Band SZBE69 uses this too") && songs.is_file(), "{}", text(&o));
    remove("gamecube:szae69", &[]);
    remove("gamecube:szbe69", &["extras"]);
    assert!(!songs.exists());
}

/// What is in the game's own folder stays when that goes, unless it has its tick, and nothing goes while its disk doesn't say
/// whether it is there: files, and folders that are content.
#[test]
#[cfg_attr(feature = "dev", ignore = "PogueDev only deletes in its own folders")]
fn content_in_the_games_folder() {
    let h = Home::new("inside");
    let h = &h;
    let each = |(key, _, id, of): (&str, &str, &str, &str)| {
        let (top, own) = (format!("{key}/KITES"), format!("{key}:{}", id.to_lowercase()));
        let (dlc, silent) = (h.0.join(&top).join("DLC"), h.0.join(&top).join("DLC.silent"));
        let set = || {
            let game = h.put(&format!("{top}/game.dat"), b"x");
            let (file, folder) = (h.put(&format!("{top}/DLC/songs"), b"songs"), h.put(&format!("{top}/DLC/more/a/b"), b"more").parent().unwrap().parent().unwrap().to_path_buf());
            h.put(&format!(".local/share/pogue/{key}/games.json"), json!({ id.to_lowercase(): { "path": h.0.join(&top), "name": "Kites", "title_id": id } }).to_string().as_bytes());
            let one = |p: &Path| json!({ "path": p, "kind": "dlc", "title_id": of, "games": if key == "gamecube" { vec!["WTSE"] } else { vec![] }, "name": p.file_name().unwrap().to_str(), "place": p });
            h.put(&format!(".local/share/pogue/{key}/extras.json"), json!([one(&file), one(&folder)]).to_string().as_bytes());
            (game, file, folder.join("a/b"))
        };
        let remove = |on: &[&str], env: &[(&str, String)]| {
            let o = h.pogue(&[&["--test-remove-game", &own, "--go"], on].concat()).envs(env.iter().cloned()).output().unwrap();
            (o.status.success(), text(&o))
        };
        let slow = [("POGUE_TEST_SLOW", format!("3000:{}", dlc.display()))];
        // no tick, on a quick disk and on a slow one
        for env in [&[][..], &slow] {
            let (game, file, more) = set();
            let (ok, said) = remove(&["files"], env);
            assert!(ok && !game.exists() && file.is_file() && more.is_file(), "{key}: {said}");
        }
        // a disk that says nothing
        let (game, file, more) = set();
        std::fs::write(&silent, "").unwrap();
        for on in [&["files"][..], &["extras"], &["files", "extras"]] {
            let (ok, said) = remove(on, &[("POGUE_TEST_SILENT", dlc.display().to_string()), ("POGUE_TEST_PATIENCE", "1".into())]);
            assert!(!ok && said.contains("Unsure") && game.is_file() && file.is_file() && more.is_file(), "{key} {on:?}: {said}");
        }
        std::fs::remove_file(&silent).unwrap();
        // with the tick, also from a slow disk
        let (ok, said) = remove(&["files", "extras"], &slow);
        assert!(ok && !game.exists() && !file.exists() && !more.exists(), "{key}: {said}");
    };
    std::thread::scope(|s| ALL.map(|c| s.spawn(move || each(c))).into_iter().for_each(|t| t.join().unwrap()));
    // the game is in a folder that is content: that can't be offered, and stays without the game
    let own = h.put("own/TEST00001/PBOOT.PBP", &of(b"\0PBP", "UPDATE|TEST00001|1.04"));
    let game = h.put("own/TEST00001/kites.iso", &disc("psp", "GAME|TEST00001|Kites"));
    h.add("psp", &h.0.join("own"));
    let o = h.pogue(&["--test-remove-game", "psp:test00001", "--go", "extras"]).output().unwrap();
    assert!(!o.status.success() && own.is_file() && game.is_file(), "{}", text(&o));
    run(&mut h.pogue(&["--test-remove-game", "psp:test00001", "--go", "files"]));
    assert!(own.is_file() && !game.exists());
}
