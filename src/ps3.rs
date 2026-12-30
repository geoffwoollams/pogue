//! PlayStation 3 games (folders, disc images and packages), run by ps3-pogue. What the PlayStations have in common is in
//! playstation.rs, what is the same for every console in consoles.rs.
//!
//! `downloads_ps3.txt` lists the program and `firmware`, the console's own software, which comes from Sony's server and
//! nowhere else.
//!
//! The settings made for each game and the game patches (RPCS3's) come from the addresses in `LIVE` while the list has no
//! `settings` or `patches`: they change too often there for a checksum, so they are fetched again once a week. An entry in
//! the list takes the place of an address, without a new Pogue: an archive with `settings.json` (the answer of that address
//! as it is), or with `patch.yml`. Either way the last good copy stays when a newer one can't be got.
use crate::consoles::{chosen, detect, progress_line, read_json, write_json, Choice, Console, Known, Options, Part, Runner, When, OFF, ON, RUNTIME};
use crate::instances::{installed, put_since, renew, whole, Packages};
use crate::jobs::Ctx;
use crate::playstation::{self as ps, RUMBLE, SHOW_FPS};
use crate::{github, util};
use serde::Deserialize;
use sha2::Digest;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct Ps3Pogue;

/// The settings made for each game and the game patches, as the list and fetched.json call them.
const ADVICE: &str = "settings";
const PATCHES: &str = "patches";

const CHOICES: &[Choice] = &[
    Choice { set: "resolution", name: n!("Resolution"), about: ps::RESOLUTION,
             values: &[("auto", n!("Automatic")), ("1", n!("Console's own, 720p (fastest)")), ("1.5", "1.5x (1080p)"), ("2", "2x (1440p)"), ("3", "3x (2160p)"), ("4", "4x (2880p)")], when: When::Always },
    Choice { set: "frame_limit", name: n!("Frame rate limit"), about: n!("Pictures a second at the most. Some games run too fast without the console's own limit."),
             values: &[("auto", n!("As the game")), ("30", "30"), ("60", "60"), ("off", n!("No limit"))], when: When::Always },
    Choice { set: "shaders", name: n!("New graphics"), about: n!("What happens the first time something is drawn: it appears a moment late, or the game stops for a moment."),
             values: &[("background", n!("Appear late")), ("wait", n!("Pause the game briefly"))], when: When::Always },
    Choice { set: "processor", name: n!("Processor"), about: n!("The faster ones help some games on a slow processor, and break others."),
             values: &[("safe", n!("Safe")), ("fast", n!("Fast")), ("fastest", n!("Fastest"))], when: When::Always },
    Choice { set: "smooth_edges", name: n!("Smooth edges"), about: n!("Off is faster on a slow graphics card."), values: ON, when: When::Always },
    Choice { set: "screen", name: n!("Picture"), about: n!("How the picture is fitted to the screen"), values: &[("smooth", n!("Smooth")), ("sharp", n!("Sharp"))], when: When::Always },
    Choice { set: "sound", name: n!("Sound"), about: n!("What the game is told is connected"), values: &[("stereo", n!("Stereo")), ("surround", n!("Surround"))], when: When::Always },
    SHOW_FPS,
    RUMBLE,
    Choice { set: "motion", name: n!("Motion sensors"), about: n!("The controller's, if it has any"), values: ON, when: When::Always },
    Choice { set: "vsync", name: n!("No torn pictures"), about: n!("Waits for the display. The game answers a little later."), values: OFF, when: When::More },
    Choice { set: "frame_skip", name: n!("Leave pictures out"), about: n!("When the graphics card is too slow for all of them"), values: OFF, when: When::More },
    Choice { set: "picture_shape", name: n!("Stretch the picture"), about: n!("Fills the screen, whatever its shape"), values: &[("game", ""), ("stretch", "")], when: When::More },
];
/// The console's language for each of Pogue's: the same where it has it.
const LANGUAGES: [(&str, &str); 17] = [("zh-CN", "zh"), ("zh-TW", "zh-TW"), ("hi", "en"), ("ar", "en"), ("id", "en"), ("vi", "en"), ("th", "en"),
                                       ("fr", "fr"), ("ru", "ru"), ("es", "es"), ("pt-BR", "pt-BR"), ("de", "de"), ("ja", "ja"), ("ko", "ko"), ("it", "it"), ("pl", "pl"), ("tr", "tr")];

impl Runner for Ps3Pogue {
    fn program(&self) -> &'static str {
        "ps3-pogue"
    }
    fn data_var(&self) -> &'static str {
        "PS3_POGUE_DATA"
    }
    fn list_url(&self) -> &'static str {
        "https://raw.githubusercontent.com/geoffwoollams/ps3-pogue/main/downloads_ps3.txt"
    }
    fn list_var(&self) -> &'static str {
        "POGUE_TEST_PS3_LIST"
    }
    fn parts(&self) -> &'static [Part] {
        const PARTS: [Part; 4] = [
            Part { name: RUNTIME, size: 20_000_000, into: "runtime", only: None, optional: false, given: None },
            Part { name: "firmware", size: 206_000_000, into: "", only: None, optional: false, given: Some("firmware") },
            Part { name: ADVICE, size: 40_000, into: "recommended", only: None, optional: true, given: None },
            Part { name: PATCHES, size: 700_000, into: "data/patches", only: None, optional: true, given: None },
        ];
        &PARTS
    }
    fn may_not_be_out(&self) -> bool {
        true
    }
    fn why(&self, said: &str) -> String {
        ps::why(Console::Ps3, said)
    }
    fn keep(&self, all: &mut BTreeMap<String, Known>, k: Known) -> String {
        let id = ps::key(&k);
        all.insert(id.clone(), k);
        id
    }
    fn settings(&self, o: &Options) -> Vec<String> {
        chosen(CHOICES, o)
    }
    fn choices(&self) -> &'static [Choice] {
        CHOICES
    }
    fn for_every_game(&self, s: &crate::settings::Settings) -> Vec<String> {
        let mut all = ps::graphics_card(s);
        if s.playstation_circle {
            all.push("confirm_button=circle".into());
        }
        // (Pogue's language may not be the desktop's)
        let now = crate::i18n::current().code;
        all.extend(LANGUAGES.iter().find(|l| l.0 == now).map(|l| format!("language={}", l.1)));
        all
    }
    fn players(&self) -> u8 {
        7
    }
    /// (closing took over 10 seconds on a busy computer, and a save may still be written)
    fn stop_wait(&self) -> std::time::Duration {
        std::time::Duration::from_secs(30)
    }
    fn patches_of(&self, k: &Known) -> Option<Vec<OsString>> {
        Some(vec![k.path.clone().into()])
    }
    fn is_heavy(&self) -> bool {
        true
    }
    fn linked(&self) -> &'static [&'static str] {
        &["patches", "rpcs3/dev_flash"]
    }
    fn before_several(&self, main: &Path, k: &Known) -> Option<String> {
        (self.names_folders(k) && !unnoted_updates(main, k).is_empty())
            .then(|| t!("Install this game's update again: only player 1 has it, and players with different versions may not find each other.").into())
    }
    /// Licences, what was made ready for this computer, and what was installed for the game, but nothing that it wrote.
    fn fill(&self, main: &Path, own: &Path, k: &Known) -> std::io::Result<()> {
        let exdata = "rpcs3/dev_hdd0/home/00000001/exdata";
        renew(&main.join(exdata), &own.join(exdata), |_| false)?;
        // (what was translated is replaced, never written to again; shaders are)
        let is_other = |n: &str| n.len() == 9 && n.is_ascii() && n[4..].bytes().all(|b| b.is_ascii_digit()) && n != k.title_id;
        let cache = "cache/rpcs3/cache";
        for f in std::fs::read_dir(main.join(cache)).into_iter().flatten().flatten() {
            if !is_other(&f.file_name().to_string_lossy()) && f.path().is_dir() {
                renew(&f.path(), &own.join(cache).join(f.file_name()), |n| n.ends_with(".obj.gz"))?;
            }
        }
        if !self.names_folders(k) {
            return Ok(());
        }
        let games = "rpcs3/dev_hdd0/game";
        let all: Packages = read_json(&packages_file(main));
        let done = own.join("packages.json");
        let mut had: Packages = read_json(&done);
        for (folder, files) in all.iter().filter(|(f, _)| f.starts_with(&k.title_id)) {
            let again = had.get(folder) != Some(files);
            installed(&main.join(games).join(folder), &own.join(games).join(folder), files, again)?;
            if again {
                had.insert(folder.clone(), files.clone());
                write_json(&done, &had).map_err(std::io::Error::other)?;
            }
        }
        // the game itself, installed when it wasn't noted what was
        if let Some(folder) = k.path.strip_prefix(main.join(games)).ok().and_then(|p| p.iter().next()) {
            if !all.contains_key(folder.to_string_lossy().as_ref()) {
                whole(&main.join(games).join(folder), &own.join(games).join(folder))?;
            }
        }
        Ok(())
    }
    fn names_folders(&self, k: &Known) -> bool {
        k.title_id.len() == 9 && ps::names_folders(k)
    }
    fn saves(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        starting_with(&data.join("rpcs3/dev_hdd0/home/00000001/savedata"), &k.title_id)
    }
    fn installed(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        starting_with(&data.join("rpcs3/dev_hdd0/game"), &k.title_id)
    }
    fn leftovers(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        vec![data.join("cache/rpcs3/cache").join(&k.title_id)]
    }

    /// What its packages put there, as it was noted when they were installed.
    fn goes_along(&self, data: &Path, k: &Known) -> Vec<PathBuf> {
        let noted: Packages = read_json(&packages_file(data));
        noted.iter().filter(|(folder, _)| folder.starts_with(&k.title_id))
            .flat_map(|(folder, files)| files.keys().map(move |f| Path::new(GAMES).join(folder).join(f))).collect()
    }
    fn is_place_of(&self, place: &Path, id: &str) -> bool {
        id.len() == 9 && place.strip_prefix(GAMES).is_ok_and(|r| r.iter().next().is_some_and(|f| f.to_string_lossy().starts_with(id)))
    }
    fn takes_in(&self, place: &Path) -> bool {
        let Some(folder) = place.strip_prefix(GAMES).ok().filter(|r| r.iter().count() > 1).and_then(|r| r.iter().next()?.to_str()) else { return false };
        folder.len() >= 9 && folder.bytes().take(9).all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            && folder.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
    }
    /// A game's folder there stays, unless a newer version came.
    fn take_in(&self, _: Console, from: &Path, files: &[PathBuf], data: &Path) -> Result<(), String> {
        let since = util::now() as i64 - 1;
        let folders: std::collections::BTreeSet<PathBuf> = files.iter().map(|f| f.iter().take(4).collect()).collect();
        for folder in folders {
            let to = data.join(&folder);
            let name = folder.file_name().unwrap_or_default().to_string_lossy().to_string();
            let mut all: Packages = read_json(&packages_file(data));
            // (one that isn't noted is the player's or a game's own. One noted with nothing in it was cut short)
            let whole = all.get(&name).is_none_or(|files| !files.is_empty());
            if to.exists() && whole && (!all.contains_key(&name) || version_of(&from.join(&folder)) <= version_of(&to)) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = all.entry(name.clone()) {
                e.insert(Default::default());
                write_json(&packages_file(data), &all)?;
            }
            for f in files.iter().filter(|f| f.starts_with(&folder)) {
                crate::consoles::move_in(&from.join(f), &data.join(f))?;
            }
            // (what a game writes there meanwhile isn't among them)
            let came = put_since(&to, since).into_iter().filter(|(f, _)| files.contains(&folder.join(f)));
            all.entry(name).or_default().extend(came);
            write_json(&packages_file(data), &all)?;
        }
        Ok(())
    }

    /// The console's own software, given by the player: a newer one than Sony's server had.
    fn take(&self, ctx: &Ctx, c: Console, place: &Path) -> Option<Result<String, String>> {
        (detect::look(place) == detect::Seen::Firmware).then(|| {
            ctx.step(t!("Installing the {console}'s own software", console = c.name()));
            c.ask_with_progress::<serde_json::Value>(ctx, c.command().arg("firmware").arg(place).arg("--progress"))
                .map(|v| {
                    let version = v["version"].as_str().unwrap_or("?");
                    if let Some(is) = c.system_software().filter(|is| is == version) {
                        crate::given::keep_copy(OWN_SOFTWARE, &is, place);
                    }
                    t!("The {console}'s own software is installed ({version})", console = c.name(), version)
                })
        })
    }

    fn prepare(&self, ctx: &Ctx, c: Console, k: Known) -> Result<Option<Known>, String> {
        let mut k = match (k.kind.as_str(), k.key.as_str()) {
            (_, "missing") => return Err(ps::no_key().into()),
            (_, "invalid") => return Err(ps::bad_key().into()),
            ("package", _) => match install(ctx, c, &k.path)? {
                Some(k) => k,
                None => return Ok(None),
            },
            _ if k.playable == Some(false) => return Err(t!("its files are damaged or incomplete").into()),
            _ => k,
        };
        // (in the player's language, when the game has it)
        let code = crate::i18n::current().code;
        if let Some(n) = [code, code.split('-').next().unwrap_or(code)].iter().find_map(|l| k.names.get(*l)).filter(|n| !n.trim().is_empty()) {
            k.name = n.clone();
        }
        Ok(Some(k))
    }

    fn after_adding(&self, _: &Ctx, _: Console, _: &[PathBuf]) -> Option<String> {
        Some(t!("A PlayStation 3 game's first start takes a few minutes, and later ones seconds.").into())
    }

    fn refresh(&self, c: Console, now: bool) -> Result<(), String> {
        // (each one, whatever happens to the other; not one that came from the list)
        let listed = crate::downloads::Installed::load(c.dir()).parts;
        LIVE.iter().map(|l| if !listed.contains_key(l.what) && (now || is_due(c, l.what)) { get_and_note(c, l) } else { Ok(()) })
            .collect::<Vec<_>>().into_iter().collect()
    }

    fn start_with(&self, c: Console, k: &Known, o: &Options) -> Result<Vec<OsString>, String> {
        let mut a: Vec<OsString> = vec!["--wait-text".into(), t!("Getting the game ready. The first time takes a few minutes.").into(), "--progress".into()];
        if let Some(text) = advice_for(c, k).filter(|_| !o.no_advice) {
            let file = c.dir().join("recommended.yml");
            // (without it a game may draw wrongly, and still starts)
            if util::write_atomic(&file, text.as_bytes()).is_ok() {
                a.extend(["--recommended".into(), file.into()]);
            }
        }
        Ok(a)
    }

    fn played(&self, c: Console, id: &str, said: &str) {
        // (it was closed before it was ready, when the last thing said about that isn't its end)
        if said.lines().filter_map(progress_line).last().is_some_and(|p| p.is_none()) {
            is_ready(c, id);
        }
    }

    fn notes(&self, c: Console, id: &str, _: &Known) -> Vec<String> {
        first_start(c, id).into_iter().collect()
    }
}

/// Where games and what belongs to them are installed.
const GAMES: &str = "rpcs3/dev_hdd0/game";

/// The licence a bought game was installed with, or the key beside a disc's image.
pub fn has_key(data: &Path, k: &Known) -> bool {
    let licences = std::fs::read_dir(data.join("rpcs3/dev_hdd0/home/00000001/exdata"));
    (!k.title_id.is_empty() && licences.into_iter().flatten().flatten().any(|f| f.file_name().to_string_lossy().contains(&format!("-{}_", k.title_id))))
        || ["dkey", "key"].iter().any(|e| k.path.is_file() && k.path.with_extension(e).is_file())
}

/// The version of what is in an installed folder ("01.05"), as its PARAM.SFO says; empty when it doesn't.
fn version_of(folder: &Path) -> String {
    let sfo = std::fs::read(folder.join("PARAM.SFO")).unwrap_or_default();
    let number = |at: usize| sfo.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let text = |at: usize| sfo.get(at..).and_then(|b| b.split(|c| *c == 0).next()).map(|b| String::from_utf8_lossy(b).trim().to_string());
    let find = |name: &str| -> Option<String> {
        let (names, values) = (number(8)?, number(12)?);
        // (an entry: where its name is, what it is, its length and room, where its value is)
        (0..number(16)?.min(64)).map(|i| 20 + i * 16)
            .find(|e| number(*e).and_then(|n| text(names + (n & 0xffff))).as_deref() == Some(name)).and_then(|e| text(values + number(e + 12)?))
    };
    if !sfo.starts_with(b"\0PSF") {
        return String::new();
    }
    find("APP_VER").or_else(|| find("VERSION")).unwrap_or_default()
}

/// The folders in `dir` whose name starts with a game's number: it has one for each of its saves.
fn starting_with(dir: &Path, id: &str) -> Vec<PathBuf> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|f| f.file_name().to_string_lossy().starts_with(id)).map(|f| f.path()).collect()
}

/// The folders of a game's updates whose files weren't noted when they were installed: other players' consoles don't have
/// them. (The program is what tells an update from what a game wrote.)
fn unnoted_updates(main: &Path, k: &Known) -> Vec<PathBuf> {
    let noted: Packages = read_json(&packages_file(main));
    starting_with(&main.join("rpcs3/dev_hdd0/game"), &k.title_id).into_iter()
        .filter(|f| !k.path.starts_with(f) && f.join("PARAM.SFO").is_file() && f.join("USRDIR/EBOOT.BIN").is_file())
        .filter(|f| f.file_name().is_some_and(|n| !noted.contains_key(n.to_string_lossy().as_ref()))).collect()
}

/// What packages put on the console's hard disk, whose data folder this is.
fn packages_file(data: &Path) -> PathBuf {
    data.with_file_name("packages.json")
}

/// Install a package. None: it was an update or extra content for a game, not a game.
fn install(ctx: &Ctx, c: Console, file: &Path) -> Result<Option<Known>, String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Done {
        installed: Vec<One>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct One {
        category: String,
        path: PathBuf,
    }
    ctx.step(t!("Installing {name}", name = file.file_name().unwrap_or_default().to_string_lossy()));
    let mut cmd = c.command();
    cmd.arg("install").arg(file).arg("--progress");
    let since = util::now() as i64 - 1;
    let done: Done = c.ask_with_progress(ctx, &mut cmd)?;
    let mut all: Packages = read_json(&packages_file(&c.data()));
    for i in &done.installed {
        if let Some(folder) = i.path.file_name() {
            all.entry(folder.to_string_lossy().into()).or_default().extend(put_since(&i.path, since));
        }
    }
    // (without the note another player's console gets a copy of the game)
    let _ = write_json(&packages_file(&c.data()), &all);
    ctx.progress(None);
    // ("GD" is data for a game that is elsewhere, on its disc)
    let Some(game) = done.installed.into_iter().find(|i| i.category != "GD") else { return Ok(None) };
    Ok(c.info(&game.path).unwrap_or_default().into_iter().find(|k| k.playable != Some(false)))
}

// ------------------------------------------------------------------------------------------------------- the first start

/// The games that were made ready for this computer, and by which ps3-pogue: another one does it again.
fn ready_file(c: Console) -> PathBuf {
    c.dir().join("ready.json")
}

/// What a game is made ready with: another version, or other patches in the game's program, do it again.
fn made_ready(c: Console, id: &str) -> String {
    let o = Options::load(c, id);
    let patches: String = o.patches.iter().map(|p| format!("|{p}{:?}", o.patch_values.get(p).into_iter().flatten().collect::<Vec<_>>())).collect();
    c.version().unwrap_or_default() + &patches
}

/// When the runner that is here now was put there.
pub fn installed_at(c: Console) -> Option<std::time::SystemTime> {
    use std::os::unix::fs::MetadataExt;
    // (its files say when they were made elsewhere)
    let t = c.binary().metadata().ok()?.ctime();
    std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(u64::try_from(t).ok()? + 1))
}

/// None is ready any more.
pub fn none_is_ready(c: Console) {
    let _ = std::fs::remove_file(ready_file(c));
}

/// A game was made ready for this computer.
pub fn is_ready(c: Console, id: &str) {
    let mut all: BTreeMap<String, String> = read_json(&ready_file(c));
    all.insert(id.to_string(), made_ready(c, id));
    let _ = write_json(&ready_file(c), &all);
}

/// All that decides what is made then, but for the computer: another one of these does it again.
pub fn made_ready_with(c: Console, id: &str, k: &Known) -> Vec<String> {
    let software = std::fs::read_to_string(c.data().join("rpcs3/dev_flash/vsh/etc/version.txt")).unwrap_or_default();
    let mut parts: Vec<String> = starting_with(&c.data().join(GAMES), &k.title_id).iter().filter(|_| !k.title_id.is_empty())
        .map(|f| format!("{} {}", f.file_name().unwrap_or_default().to_string_lossy(), version_of(f))).collect();
    parts.sort();
    [made_ready(c, id), advice_for(c, k).unwrap_or_default(), software].into_iter().chain(parts).collect()
}

/// What to say about a game that isn't ready yet: its next start takes minutes.
pub fn first_start(c: Console, id: &str) -> Option<String> {
    let all: BTreeMap<String, String> = read_json(&ready_file(c));
    match all.get(id) {
        None => Some(t!("The first start takes a few minutes: the game is made ready for this computer. Later starts take seconds.").into()),
        Some(v) if *v != made_ready(c, id) => Some(t!("The next start may take a few minutes again: what the game runs with has changed.").into()),
        _ => None,
    }
}

// --------------------------------------------------------------------------------------- settings and patches

/// What comes from an address that changes, until the list has it.
struct Live {
    what: &'static str,
    /// Names another address or a file, for testing.
    var: &'static str,
    url: &'static str,
    /// What the offline installer's copy of it is called, for when there is no internet.
    left: &'static str,
    get: fn(Console, &Live) -> Result<(), String>,
    failed: &'static str,
}
const LIVE: [Live; 2] = [
    Live { what: ADVICE, var: "POGUE_TEST_PS3_SETTINGS", url: "https://api.rpcs3.net/config/?api=v1", left: "live-settings.json", get: get_advice,
           failed: n!("The settings made for each game can't be downloaded at the moment") },
    Live { what: PATCHES, var: "POGUE_TEST_PS3_PATCHES", url: "https://rpcs3.net/compatibility?patch&api=v1&v=1.2", left: "live-patches.json", get: get_patches,
           failed: n!("The game patches can't be downloaded at the moment") },
];
const WEEK: u64 = 7 * 24 * 3600;
/// Not tried again sooner after it failed.
const REST: u64 = 3 * 24 * 3600;
/// The most that is taken of either.
/// System software that the player brought, among what Pogue keeps.
pub const OWN_SOFTWARE: &str = "own/ps3";
pub const MOST: u64 = 64 << 20;

/// When each was got, and last tried.
#[derive(serde::Serialize, Deserialize, Default, Clone, Copy)]
struct Got {
    at: u64,
    tried: u64,
}

fn got_file(c: Console) -> PathBuf {
    c.dir().join("fetched.json")
}

fn is_due(c: Console, what: &str) -> bool {
    let g = read_json::<BTreeMap<String, Got>>(&got_file(c)).get(what).copied().unwrap_or_default();
    // (a clock that was wrong doesn't stop it for ever)
    let now = util::now();
    now.abs_diff(g.at) > WEEK && now.abs_diff(g.tried) > REST
}

fn get_and_note(c: Console, l: &Live) -> Result<(), String> {
    let r = (l.get)(c, l);
    let mut all: BTreeMap<String, Got> = read_json(&got_file(c));
    let g = all.entry(l.what.to_string()).or_default();
    g.tried = util::now();
    if r.is_ok() {
        g.at = g.tried;
    }
    let _ = write_json(&got_file(c), &all);
    r.map_err(|e| {
        // (the player is told what, and a report's log why)
        eprintln!("{}: {e}", l.what);
        crate::i18n::tr(l.failed).to_string()
    })
}

/// Where the owner's desk leaves one of them, by its name there ("ps3-settings").
pub fn left_of_desk(name: &str) -> Option<PathBuf> {
    live_of(name).map(|l| Console::Ps3.cache().join(l.left))
}
fn live_of(name: &str) -> Option<&'static Live> {
    let name = name.strip_prefix("ps3-")?;
    LIVE.iter().find(|l| l.left.strip_prefix("live-").and_then(|n| n.strip_suffix(".json")) == Some(name))
}

/// Read what the desk left.
pub fn use_left(name: &str) -> Result<(), String> {
    live_of(name).map_or(Ok(()), |l| get_and_note(Console::Ps3, l))
}

/// When the settings made for each game were last got.
pub fn advice_from() -> Option<u64> {
    read_json::<BTreeMap<String, Got>>(&got_file(Console::Ps3)).get(ADVICE).map(|g| g.at).filter(|t| *t > 0)
}

/// `more`: added to the address.
fn answer<T: serde::de::DeserializeOwned>(l: &Live, more: &str) -> Result<T, String> {
    let url = format!("{}{more}", l.url);
    let at = std::env::var(l.var).ok().filter(|v| !v.is_empty());
    let text = match &at {
        Some(p) if !p.contains("://") => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}")),
        _ => github::fetch_text_up_to(at.as_deref().unwrap_or(&url), MOST),
    }.or_else(|e| std::fs::read_to_string(Console::Ps3.cache().join(l.left)).map_err(|_| e))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}")) // not translated: only the address and the error
}

#[derive(Deserialize, serde::Serialize, Default)]
#[serde(default)]
struct Advice {
    return_code: i32,
    games: BTreeMap<String, One>,
}
#[derive(Deserialize, serde::Serialize, Default)]
#[serde(default)]
struct One {
    config: String,
}

fn advice_file(c: Console) -> PathBuf {
    c.dir().join("recommended/settings.json")
}

fn get_advice(c: Console, l: &Live) -> Result<(), String> {
    let a: Advice = answer(l, "")?;
    if a.return_code != 0 || a.games.is_empty() {
        return Err(format!("return code {}", a.return_code)); // not translated: for a report's log
    }
    write_json(&advice_file(c), &a)
}

/// The settings made for a game. Ones that name a place on this computer, or something besides how the console works, aren't
/// taken: they come from elsewhere.
fn advice_for(c: Console, k: &Known) -> Option<String> {
    let text = read_json::<Advice>(&advice_file(c)).games.remove(&k.title_id)?.config;
    is_harmless(&text).then_some(text)
}

fn is_harmless(text: &str) -> bool {
    const PARTS: [&str; 5] = ["Core:", "Video:", "Audio:", "Input/Output:", "VFS:"];
    !text.trim().is_empty() && text.len() < 100_000
        && text.lines().filter(|l| !l.trim().is_empty()).all(|l| PARTS.contains(&l.trim_end()) || (l.starts_with(' ') && !l.contains(['/', '\\', '$', '&', '*']) || l.trim() == "RSX FIFO Fetch Accuracy: Ordered & Atomic"))
}

/// Whether there are settings made for a game.
pub fn has_advice(k: &Known) -> bool {
    advice_for(Console::Ps3, k).is_some()
}

/// The versions of a game that there are patches for, besides the one that is here.
pub fn patched_versions(k: &Known) -> Vec<String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Here {
        version: String,
        /// The one that is started, when an update is installed.
        update: String,
    }
    let c = Console::Ps3;
    let Ok(here) = c.ask::<Vec<Here>>(c.command().arg("info").arg(&k.path)) else { return Vec::new() };
    let here = here.into_iter().next().unwrap_or_default();
    let all: Vec<OtherPatch> = c.ask(c.command().arg("patches").arg(&k.path).arg("--all")).unwrap_or_default();
    versions_of(&all, if here.update.is_empty() { &here.version } else { &here.update })
}

/// A patch as `patches --all` tells of it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct OtherPatch {
    for_version: Option<String>,
    fits: bool,
    every_game: bool,
}

/// (one for the version HERE that doesn't fit is for another edition's program)
fn versions_of(all: &[OtherPatch], here: &str) -> Vec<String> {
    let some = all.iter().filter(|p| !p.fits && !p.every_game).filter_map(|p| p.for_version.clone());
    some.filter(|v| !v.is_empty() && v != here).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
}

fn get_patches(c: Console, l: &Live) -> Result<(), String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Patches {
        return_code: i32,
        sha256: String,
        patch: String,
    }
    let sum = |text: &[u8]| sha2::Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let file = c.data().join("patches/patch.yml");
    // (told which one is here, the server only sends a newer one)
    let here = std::fs::read(&file).ok().map(|t| sum(&t));
    let p: Patches = answer(l, &here.as_ref().map(|h| format!("&sha256={h}")).unwrap_or_default())?;
    if here.is_some_and(|h| p.return_code == 1 || p.sha256.eq_ignore_ascii_case(&h)) {
        return Ok(());
    }
    let sum = sum(p.patch.as_bytes());
    if p.return_code != 0 || p.patch.is_empty() || !p.sha256.eq_ignore_ascii_case(&sum) {
        return Err(format!("return code {}, or not what its checksum says", p.return_code)); // not translated: for a report's log
    }
    std::fs::create_dir_all(file.parent().unwrap_or(&file)).and_then(|_| util::write_atomic(&file, p.patch.as_bytes())).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_for_other_versions() {
        let all: Vec<OtherPatch> = serde_json::from_str(r#"[
            {"name": "A", "for_version": "01.22", "fits": false, "every_game": false}, {"name": "B", "for_version": "01.05", "fits": false, "every_game": false},
            {"name": "C", "for_version": "01.22", "fits": false, "every_game": false}, {"name": "Another program's", "for_version": "01.00", "fits": false, "every_game": false},
            {"name": "Any", "for_version": null, "fits": false, "every_game": false}, {"name": "Everywhere", "for_version": "01.09", "fits": false, "every_game": true}]"#).unwrap();
        assert_eq!(versions_of(&all, "01.00"), ["01.05", "01.22"]);
        assert_eq!(versions_of(&all, "01.22"), ["01.00", "01.05"]);
        assert!(versions_of(&[], "01.00").is_empty());
    }

    #[test]
    fn settings_from_elsewhere() {
        assert!(is_harmless("Video:\n  Read Color Buffers: true\n  Vulkan:\n    Asynchronous Texture Streaming: true"));
        assert!(is_harmless("Core:\n  Libraries Control:\n    - libvdec.sprx:lle\nInput/Output:\n  Keyboard: Basic\n  Camera: Qt"));
        assert!(is_harmless("Core:\n  RSX FIFO Fetch Accuracy: Ordered & Atomic"));
        for bad in ["", "Net:\n  Internet enabled: Connected", "VFS:\n  Enable /host_root/: true", "Video: {}", "Core:\n  X: $(EmulatorDir)", "Core:\n\tX: ../.."] {
            assert!(!is_harmless(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_games_files_on_the_hard_disk() {
        let d = std::env::temp_dir().join(format!("pogue-ps3-files-{}", std::process::id()));
        for f in ["home/00000001/savedata/BCUS98362PROFILE", "home/00000001/savedata/BCUS98363", "game/BCUS98362", "game/BCUS98362DATA", "game/NPUA80001"] {
            std::fs::create_dir_all(d.join("rpcs3/dev_hdd0").join(f)).unwrap();
        }
        let k = Known { title_id: "BCUS98362".into(), ..Default::default() };
        assert!(Ps3Pogue.names_folders(&k) && !Ps3Pogue.names_folders(&Known { title_id: "BCUS9836".into(), ..Default::default() }));
        assert_eq!(Ps3Pogue.saves(&d, &k), [d.join("rpcs3/dev_hdd0/home/00000001/savedata/BCUS98362PROFILE")]);
        assert_eq!(Ps3Pogue.installed(&d, &k).len(), 2);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn updates_that_were_not_noted() {
        let d = std::env::temp_dir().join(format!("pogue-ps3-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (main, k) = (d.join("data"), Known { title_id: "BLES00001".into(), ..Default::default() });
        let file = |f: &str| {
            let f = main.join("rpcs3/dev_hdd0/game").join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "x").unwrap();
        };
        // what the game wrote is no update, and another game's isn't this one's
        for f in ["BLES00001_DATA/PARAM.SFO", "BLES00001_DATA/USRDIR/data", "BLES00002/PARAM.SFO", "BLES00002/USRDIR/EBOOT.BIN"] {
            file(f);
        }
        assert!(Ps3Pogue.before_several(&main, &k).is_none());
        file("BLES00001/PARAM.SFO");
        file("BLES00001/USRDIR/EBOOT.BIN");
        assert!(Ps3Pogue.before_several(&main, &k).is_some());
        // a game that was installed itself is copied whole
        let own = Known { path: main.join("rpcs3/dev_hdd0/game/BLES00001"), ..k.clone() };
        assert!(Ps3Pogue.before_several(&main, &own).is_none());
        // installed again, it is noted
        write_json(&packages_file(&main), &Packages::from([("BLES00001".into(), Default::default())])).unwrap();
        assert!(Ps3Pogue.before_several(&main, &k).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
